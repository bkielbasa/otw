/* What an open handle of a deleted registry key answers (#2209): every
 * ADVAPI32 and NTDLL key call on it, after the key was deleted through
 * its parent, through itself, by NtDeleteKey, by RegDeleteTree, in a
 * transaction, by another process, through HKEY_CLASSES_ROOT's merged
 * view and in a WOW64 view; pending change notifications; a duplicate; the
 * key made again under the same name while the old handle is open.
 *
 * Everything is under HKEY_CURRENT_USER (Software\OTW2209Probe and
 * Software\Classes\OTW2209.*), removed at the start and at the end.
 *
 * One line per call: `SECTION CASE: RESULT` (a Win32 error in decimal, an
 * NTSTATUS in hex, `set`/`unset` for an event).
 *
 * cl /nologo /W3 key2209.c advapi32.lib ktmw32.lib
 * key2209.exe > key2209.txt */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define WINVER 0x0A00
#include <windows.h>
#include <ktmw32.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#define BASE L"Software\\OTW2209Probe"
#define CLS L"Software\\Classes\\OTW2209.cls"
#define CLS2 L"Software\\Classes\\OTW2209.cls2"
#define CLSID_KEY L"Software\\Classes\\CLSID\\{02209AAA-0000-4000-8000-0000000022F9}"
#define CLSID_KEY32 L"Software\\Classes\\WOW6432Node\\CLSID\\{02209AAA-0000-4000-8000-0000000022F9}"

typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct {
    ULONG Length;
    HANDLE RootDirectory;
    USTR *ObjectName;
    ULONG Attributes;
    PVOID SecurityDescriptor;
    PVOID SecurityQualityOfService;
} OATTR;
typedef LONG(NTAPI *QueryKeyFn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *EnumFn)(HANDLE, ULONG, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *QueryValueFn)(HANDLE, USTR *, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *SetValueFn)(HANDLE, USTR *, ULONG, ULONG, PVOID, ULONG);
typedef LONG(NTAPI *DeleteValueFn)(HANDLE, USTR *);
typedef LONG(NTAPI *HandleFn)(HANDLE);
typedef LONG(NTAPI *OpenKeyFn)(PHANDLE, ACCESS_MASK, OATTR *);
typedef LONG(NTAPI *CreateKeyFn)(PHANDLE, ACCESS_MASK, OATTR *, ULONG, USTR *, ULONG, PULONG);
typedef LONG(NTAPI *NotifyFn)(HANDLE, HANDLE, PVOID, PVOID, PVOID, ULONG, BOOLEAN, PVOID, ULONG, BOOLEAN);
typedef LONG(NTAPI *QueryObjectFn)(HANDLE, ULONG, PVOID, ULONG, PULONG);

static QueryKeyFn nt_query_key;
static EnumFn nt_enum_key, nt_enum_value;
static QueryValueFn nt_query_value;
static SetValueFn nt_set_value;
static DeleteValueFn nt_delete_value;
static HandleFn nt_delete_key, nt_flush_key;
static OpenKeyFn nt_open_key;
static CreateKeyFn nt_create_key;
static NotifyFn nt_notify;
static QueryObjectFn nt_query_object;

static void W(const char *section, const char *what, LONG r) {
    printf("%s %s: %ld\n", section, what, r);
}

static void N(const char *section, const char *what, LONG status) {
    printf("%s %s: %08lx\n", section, what, (unsigned long)status);
}

static const char *state(HANDLE event, DWORD wait) {
    return WaitForSingleObject(event, wait) == WAIT_OBJECT_0 ? "set" : "unset";
}

static USTR ustr(const wchar_t *text) {
    USTR u;
    u.Length = (USHORT)(wcslen(text) * 2);
    u.MaximumLength = u.Length + 2;
    u.Buffer = (PWSTR)text;
    return u;
}

/* Make BASE\name with a value "v" (and, with `sub`, a subkey "sub" that
 * has a value "v" and a subkey "deep"). An open handle of it. */
static HKEY make(const wchar_t *name, int sub) {
    wchar_t path[200];
    HKEY key = NULL, child = NULL, deep = NULL;
    DWORD one = 1;
    swprintf(path, 200, L"%ls\\%ls", BASE, name);
    RegCreateKeyExW(HKEY_CURRENT_USER, path, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL);
    RegSetValueExW(key, L"v", 0, REG_DWORD, (const BYTE *)&one, 4);
    if (sub) {
        RegCreateKeyExW(key, L"sub", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &child, NULL);
        RegSetValueExW(child, L"v", 0, REG_DWORD, (const BYTE *)&one, 4);
        RegCreateKeyExW(child, L"deep", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &deep, NULL);
        RegCloseKey(deep);
        RegCloseKey(child);
    }
    return key;
}

static HKEY open_base(void) {
    HKEY key = NULL;
    RegCreateKeyExW(HKEY_CURRENT_USER, BASE, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL);
    return key;
}

static LONG info(HKEY h) {
    DWORD subkeys = 0, values = 0;
    return RegQueryInfoKeyW(h, NULL, NULL, NULL, &subkeys, NULL, NULL, &values, NULL, NULL, NULL, NULL);
}

/* The calls that read: safe on any handle. */
static void reads(const char *s, HKEY h) {
    BYTE buf[64];
    wchar_t name[64];
    DWORD n, type = 0;
    LONG cb;
    HKEY k;
    HANDLE e = CreateEventW(NULL, TRUE, FALSE, NULL);

    n = sizeof buf;
    W(s, "RegQueryValueExW v", RegQueryValueExW(h, L"v", NULL, &type, buf, &n));
    n = sizeof buf;
    W(s, "RegQueryValueExW missing", RegQueryValueExW(h, L"nope", NULL, &type, buf, &n));
    n = 0;
    W(s, "RegQueryValueExW size only", RegQueryValueExW(h, L"v", NULL, NULL, NULL, &n));
    W(s, "RegQueryValueExW nothing asked", RegQueryValueExW(h, L"v", NULL, NULL, NULL, NULL));
    n = sizeof buf;
    W(s, "RegGetValueW v", RegGetValueW(h, NULL, L"v", RRF_RT_ANY, NULL, buf, &n));
    n = sizeof buf;
    W(s, "RegGetValueW sub v", RegGetValueW(h, L"sub", L"v", RRF_RT_ANY, NULL, buf, &n));
    cb = sizeof buf;
    W(s, "RegQueryValueW", RegQueryValueW(h, NULL, (LPWSTR)buf, &cb));
    cb = sizeof buf;
    W(s, "RegQueryValueW sub", RegQueryValueW(h, L"sub", (LPWSTR)buf, &cb));
    n = 64;
    W(s, "RegEnumValueW 0", RegEnumValueW(h, 0, name, &n, NULL, NULL, NULL, NULL));
    n = 64;
    W(s, "RegEnumValueW 9", RegEnumValueW(h, 9, name, &n, NULL, NULL, NULL, NULL));
    n = 64;
    W(s, "RegEnumKeyExW 0", RegEnumKeyExW(h, 0, name, &n, NULL, NULL, NULL, NULL));
    n = 64;
    W(s, "RegEnumKeyExW 9", RegEnumKeyExW(h, 9, name, &n, NULL, NULL, NULL, NULL));
    W(s, "RegEnumKeyW 0", RegEnumKeyW(h, 0, name, 64));
    W(s, "RegQueryInfoKeyW", info(h));
    W(s, "RegQueryInfoKeyW nothing asked", RegQueryInfoKeyW(h, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL));
    k = NULL;
    W(s, "RegOpenKeyExW sub", RegOpenKeyExW(h, L"sub", 0, KEY_READ, &k));
    if (k) RegCloseKey(k);
    k = NULL;
    W(s, "RegOpenKeyExW missing", RegOpenKeyExW(h, L"nope", 0, KEY_READ, &k));
    if (k) RegCloseKey(k);
    k = NULL;
    W(s, "RegOpenKeyExW empty name", RegOpenKeyExW(h, L"", 0, KEY_READ, &k));
    if (k && k != h) RegCloseKey(k);
    k = NULL;
    W(s, "RegOpenKeyExW no name", RegOpenKeyExW(h, NULL, 0, KEY_READ, &k));
    if (k && k != h) RegCloseKey(k);
    k = NULL;
    {
        LONG r = RegOpenKeyW(h, NULL, &k);
        printf("%s RegOpenKeyW no name: %ld %s\n", s, r, k == h ? "the same handle" : k ? "another handle" : "none");
        if (k && k != h) RegCloseKey(k);
    }
    k = NULL;
    W(s, "RegOpenKeyW sub", RegOpenKeyW(h, L"sub", &k));
    if (k) RegCloseKey(k);
    n = 0;
    W(s, "RegGetKeySecurity size", RegGetKeySecurity(h, OWNER_SECURITY_INFORMATION, NULL, &n));
    W(s, "RegFlushKey", RegFlushKey(h));
    W(s, "RegNotifyChangeKeyValue bad filter", RegNotifyChangeKeyValue(h, FALSE, 0x100, e, TRUE));
    W(s, "RegNotifyChangeKeyValue no event", RegNotifyChangeKeyValue(h, FALSE, REG_NOTIFY_CHANGE_NAME, NULL, TRUE));
    W(s, "RegNotifyChangeKeyValue", RegNotifyChangeKeyValue(h, FALSE, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, e, TRUE));
    printf("%s RegNotifyChangeKeyValue event: %s\n", s, state(e, 200));
    CloseHandle(e);
}

/* NTDLL's calls: none changes a key that is there but NtSetValueKey of
 * "w" and NtCreateKey of "made2". */
static void natives(const char *s, HKEY h, int writes) {
    static __declspec(align(16)) unsigned char buf[1024];
    char what[64];
    ULONG res, cls;
    USTR v = ustr(L"v"), w = ustr(L"w"), nope = ustr(L"nope"), sub = ustr(L"sub"), empty = ustr(L""), made = ustr(L"made2");
    OATTR oa;
    HANDLE k, e;
    DWORD one = 1;
    unsigned char iosb[16];

    for (cls = 0; cls <= 9; cls++) {
        sprintf(what, "NtQueryKey %lu", cls);
        res = 0;
        N(s, what, nt_query_key(h, cls, buf, sizeof buf, &res));
    }
    res = 0;
    N(s, "NtQueryKey 0 no room", nt_query_key(h, 0, buf, 0, &res));
    N(s, "NtEnumerateKey 0", nt_enum_key(h, 0, 0, buf, sizeof buf, &res));
    N(s, "NtEnumerateValueKey 0", nt_enum_value(h, 0, 0, buf, sizeof buf, &res));
    N(s, "NtQueryValueKey v", nt_query_value(h, &v, 2, buf, sizeof buf, &res));
    N(s, "NtQueryValueKey missing", nt_query_value(h, &nope, 2, buf, sizeof buf, &res));
    N(s, "NtDeleteValueKey missing", nt_delete_value(h, &nope));
    N(s, "NtFlushKey", nt_flush_key(h));
    memset(&oa, 0, sizeof oa);
    oa.Length = sizeof oa;
    oa.RootDirectory = h;
    oa.Attributes = 0x40; /* OBJ_CASE_INSENSITIVE */
    oa.ObjectName = &sub;
    k = NULL;
    N(s, "NtOpenKey sub", nt_open_key(&k, KEY_READ, &oa));
    if (k) CloseHandle(k);
    oa.ObjectName = &nope;
    k = NULL;
    N(s, "NtOpenKey missing", nt_open_key(&k, KEY_READ, &oa));
    if (k) CloseHandle(k);
    oa.ObjectName = &empty;
    k = NULL;
    N(s, "NtOpenKey empty name", nt_open_key(&k, KEY_READ, &oa));
    if (k) CloseHandle(k);
    res = 0;
    N(s, "NtQueryObject basic", nt_query_object(h, 0, buf, 56, &res));
    res = 0;
    N(s, "NtQueryObject name", nt_query_object(h, 1, buf, sizeof buf, &res));
    e = CreateEventW(NULL, TRUE, FALSE, NULL);
    N(s, "NtNotifyChangeKey", nt_notify(h, e, NULL, NULL, iosb, REG_NOTIFY_CHANGE_NAME, FALSE, NULL, 0, TRUE));
    printf("%s NtNotifyChangeKey event: %s\n", s, state(e, 200));
    CloseHandle(e);
    if (writes) {
        N(s, "NtSetValueKey w", nt_set_value(h, &w, 0, REG_DWORD, &one, 4));
        oa.ObjectName = &made;
        k = NULL;
        res = 0;
        N(s, "NtCreateKey made2", nt_create_key(&k, KEY_ALL_ACCESS, &oa, 0, NULL, 0, &res));
        if (k) CloseHandle(k);
    }
}

/* The calls that write (under HKEY_CURRENT_USER only: never through a
 * handle HKEY_CLASSES_ROOT gave). */
static void writes(const char *s, HKEY h) {
    DWORD one = 1, disposition = 0;
    HKEY k;
    HANDLE copy = NULL;
    BOOL ok;

    W(s, "RegSetValueExW w", RegSetValueExW(h, L"w", 0, REG_DWORD, (const BYTE *)&one, 4));
    W(s, "RegSetValueW", RegSetValueW(h, NULL, REG_SZ, L"x", 2));
    W(s, "RegSetValueW sub3", RegSetValueW(h, L"sub3", REG_SZ, L"x", 2));
    W(s, "RegSetKeyValueW own", RegSetKeyValueW(h, NULL, L"w", REG_DWORD, &one, 4));
    W(s, "RegSetKeyValueW sub2", RegSetKeyValueW(h, L"sub2", L"w", REG_DWORD, &one, 4));
    W(s, "RegDeleteValueW missing", RegDeleteValueW(h, L"nope"));
    W(s, "RegDeleteValueW w", RegDeleteValueW(h, L"w"));
    W(s, "RegDeleteKeyValueW missing", RegDeleteKeyValueW(h, NULL, L"nope"));
    k = NULL;
    W(s, "RegCreateKeyExW made", RegCreateKeyExW(h, L"made", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, &disposition));
    if (k) RegCloseKey(k);
    k = NULL;
    W(s, "RegCreateKeyExW empty name", RegCreateKeyExW(h, L"", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, &disposition));
    if (k && k != h) RegCloseKey(k);
    k = NULL;
    W(s, "RegCreateKeyW made", RegCreateKeyW(h, L"made", &k));
    if (k) RegCloseKey(k);
    W(s, "RegDeleteKeyW missing", RegDeleteKeyW(h, L"nope"));
    W(s, "RegDeleteKeyExW missing", RegDeleteKeyExW(h, L"nope", 0, 0));
    W(s, "RegDeleteTreeW missing", RegDeleteTreeW(h, L"nope"));
    W(s, "RegSetKeySecurity", RegSetKeySecurity(h, DACL_SECURITY_INFORMATION, NULL));
    SetLastError(0);
    ok = DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
    printf("%s DuplicateHandle: %d err %lu\n", s, ok, GetLastError());
    if (ok) {
        W(s, "duplicate RegQueryInfoKeyW", info((HKEY)copy));
        W(s, "duplicate RegCloseKey", RegCloseKey((HKEY)copy));
    }
}

static void all(const char *s, HKEY h) {
    reads(s, h);
    natives(s, h, 1);
    writes(s, h);
}

static void cleanup(void) {
    RegDeleteTreeW(HKEY_CURRENT_USER, BASE);
    RegDeleteKeyW(HKEY_CURRENT_USER, BASE);
    RegDeleteTreeW(HKEY_CURRENT_USER, CLS);
    RegDeleteKeyW(HKEY_CURRENT_USER, CLS);
    RegDeleteTreeW(HKEY_CURRENT_USER, CLS2);
    RegDeleteKeyW(HKEY_CURRENT_USER, CLS2);
    RegDeleteKeyExW(HKEY_CURRENT_USER, CLSID_KEY, KEY_WOW64_64KEY, 0);
    RegDeleteKeyExW(HKEY_CURRENT_USER, CLSID_KEY, KEY_WOW64_32KEY, 0);
    RegDeleteKeyExW(HKEY_CURRENT_USER, CLSID_KEY32, KEY_WOW64_64KEY, 0);
}

/* A key deleted through its parent: every call, pending notifications, a
 * duplicate, the key made again. */
static void through_parent(void) {
    const char *s = "parent";
    HKEY base = open_base(), base2 = open_base(), base3 = open_base();
    HKEY top = NULL, h = make(L"k1", 0), other = NULL, again = NULL;
    HANDLE copy = NULL, on_key, on_parent, on_parent_values, on_tree;
    DWORD two = 2, disposition = 0, n, type;
    BYTE buf[16];

    RegOpenKeyExW(HKEY_CURRENT_USER, L"Software", 0, KEY_READ, &top);
    RegOpenKeyExW(base, L"k1", 0, KEY_ALL_ACCESS, &other);
    DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
    on_key = CreateEventW(NULL, TRUE, FALSE, NULL);
    on_parent = CreateEventW(NULL, TRUE, FALSE, NULL);
    on_parent_values = CreateEventW(NULL, TRUE, FALSE, NULL);
    on_tree = CreateEventW(NULL, TRUE, FALSE, NULL);
    W(s, "notify on the key", RegNotifyChangeKeyValue(other, FALSE, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, on_key, TRUE));
    W(s, "notify on its parent, names", RegNotifyChangeKeyValue(base2, FALSE, REG_NOTIFY_CHANGE_NAME, on_parent, TRUE));
    W(s, "notify on its parent, values", RegNotifyChangeKeyValue(base3, FALSE, REG_NOTIFY_CHANGE_LAST_SET, on_parent_values, TRUE));
    W(s, "notify above with the subtree, names", RegNotifyChangeKeyValue(top, TRUE, REG_NOTIFY_CHANGE_NAME, on_tree, TRUE));
    W(s, "RegDeleteKeyW k1", RegDeleteKeyW(base, L"k1"));
    printf("%s after the delete: the key's event %s, its parent's names %s, its parent's values %s, the subtree's %s\n", s,
           state(on_key, 3000), state(on_parent, 3000), state(on_parent_values, 500), state(on_tree, 3000));
    W(s, "RegDeleteKeyW k1 again", RegDeleteKeyW(base, L"k1"));
    W(s, "RegOpenKeyExW k1 by name", RegOpenKeyExW(base, L"k1", 0, KEY_READ, &again));
    all(s, h);
    W(s, "the other handle RegQueryInfoKeyW", info(other));
    ResetEvent(on_key);
    W(s, "the other handle notify again", RegNotifyChangeKeyValue(other, FALSE, REG_NOTIFY_CHANGE_NAME, on_key, TRUE));
    printf("%s the other handle notify again event: %s\n", s, state(on_key, 200));
    W(s, "the duplicate made before RegQueryInfoKeyW", info((HKEY)copy));
    /* The key made again under the same name. */
    again = NULL;
    W(s, "RegCreateKeyExW k1 made again", RegCreateKeyExW(base, L"k1", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &again, &disposition));
    printf("%s made again disposition: %lu\n", s, disposition);
    W(s, "new handle RegSetValueExW v2", RegSetValueExW(again, L"v2", 0, REG_DWORD, (const BYTE *)&two, 4));
    n = sizeof buf;
    W(s, "old handle RegQueryValueExW v2", RegQueryValueExW(h, L"v2", NULL, &type, buf, &n));
    W(s, "old handle RegQueryInfoKeyW", info(h));
    W(s, "old handle RegSetValueExW", RegSetValueExW(h, L"w", 0, REG_DWORD, (const BYTE *)&two, 4));
    W(s, "the duplicate RegQueryInfoKeyW", info((HKEY)copy));
    n = sizeof buf;
    W(s, "new handle RegQueryValueExW v2", RegQueryValueExW(again, L"v2", NULL, &type, buf, &n));
    n = sizeof buf;
    W(s, "new handle RegQueryValueExW w", RegQueryValueExW(again, L"w", NULL, &type, buf, &n));
    W(s, "old handle RegCloseKey", RegCloseKey(h));
    W(s, "old handle RegCloseKey again", RegCloseKey(h));
    W(s, "the other handle RegCloseKey", RegCloseKey(other));
    W(s, "the duplicate RegCloseKey", RegCloseKey((HKEY)copy));
    W(s, "new handle RegQueryInfoKeyW", info(again));
    RegCloseKey(again);
    RegDeleteKeyW(base, L"k1");
    RegCloseKey(base);
    RegCloseKey(base2);
    RegCloseKey(base3);
    RegCloseKey(top);
}

/* A key deleted through its own handle, then asked to go again. */
static void through_itself(void) {
    const char *s = "itself";
    HKEY base = open_base(), h = make(L"k2", 0), other = NULL;

    RegOpenKeyExW(base, L"k2", 0, KEY_ALL_ACCESS, &other);
    W(s, "RegDeleteKeyW empty name", RegDeleteKeyW(h, L""));
    W(s, "RegQueryInfoKeyW", info(h));
    W(s, "the other handle RegQueryInfoKeyW", info(other));
    W(s, "RegDeleteKeyW empty name again", RegDeleteKeyW(h, L""));
    W(s, "RegDeleteKeyExW empty name again", RegDeleteKeyExW(h, L"", 0, 0));
    W(s, "RegDeleteTreeW no name", RegDeleteTreeW(h, NULL));
    N(s, "NtDeleteKey again", nt_delete_key(h));
    N(s, "NtDeleteKey through the other handle", nt_delete_key(other));
    W(s, "RegDeleteKeyW k2 through its parent", RegDeleteKeyW(base, L"k2"));
    W(s, "RegCloseKey", RegCloseKey(h));
    RegCloseKey(other);
    RegCloseKey(base);
}

/* NtDeleteKey. */
static void by_ntdll(void) {
    const char *s = "ntdll";
    HKEY base = open_base(), h = make(L"k3", 0), other = NULL, with_sub = make(L"k3s", 1);

    RegOpenKeyExW(base, L"k3", 0, KEY_ALL_ACCESS, &other);
    N(s, "NtDeleteKey", nt_delete_key(h));
    reads(s, h);
    natives(s, h, 1);
    W(s, "the other handle RegQueryInfoKeyW", info(other));
    N(s, "NtDeleteKey again", nt_delete_key(h));
    W(s, "RegCloseKey", RegCloseKey(h));
    RegCloseKey(other);
    N(s, "NtDeleteKey of a key with a subkey", nt_delete_key(with_sub));
    W(s, "a key with a subkey RegQueryInfoKeyW", info(with_sub));
    W(s, "RegDeleteKeyW of a key with a subkey", RegDeleteKeyW(base, L"k3s"));
    RegCloseKey(with_sub);
    RegDeleteTreeW(base, L"k3s");
    RegCloseKey(base);
}

/* RegDeleteTree: the key and what is under it. */
static void by_tree(void) {
    const char *s = "tree";
    HKEY base = open_base(), h = make(L"k4", 1), sub = NULL, deep = NULL, again = NULL;
    BYTE buf[16];
    DWORD n, type;

    RegOpenKeyExW(h, L"sub", 0, KEY_ALL_ACCESS, &sub);
    RegOpenKeyExW(h, L"sub\\deep", 0, KEY_ALL_ACCESS, &deep);
    W(s, "RegDeleteTreeW k4", RegDeleteTreeW(base, L"k4"));
    W(s, "the key RegQueryInfoKeyW", info(h));
    W(s, "its subkey RegQueryInfoKeyW", info(sub));
    W(s, "the key under that RegQueryInfoKeyW", info(deep));
    n = sizeof buf;
    W(s, "its subkey RegQueryValueExW v", RegQueryValueExW(sub, L"v", NULL, &type, buf, &n));
    W(s, "RegOpenKeyExW sub under the key", RegOpenKeyExW(h, L"sub", 0, KEY_READ, &again));
    RegCloseKey(h);
    RegCloseKey(sub);
    RegCloseKey(deep);

    /* Without a name: what is under the key goes, the key stays. */
    h = make(L"k4b", 1);
    sub = deep = NULL;
    RegOpenKeyExW(h, L"sub", 0, KEY_ALL_ACCESS, &sub);
    RegOpenKeyExW(h, L"sub\\deep", 0, KEY_ALL_ACCESS, &deep);
    W(s, "RegDeleteTreeW no name", RegDeleteTreeW(h, NULL));
    W(s, "cleared: the key RegQueryInfoKeyW", info(h));
    n = sizeof buf;
    W(s, "cleared: the key RegQueryValueExW v", RegQueryValueExW(h, L"v", NULL, &type, buf, &n));
    W(s, "cleared: its subkey RegQueryInfoKeyW", info(sub));
    W(s, "cleared: the key under that RegQueryInfoKeyW", info(deep));
    /* The subkey made again: its old handle. */
    again = NULL;
    W(s, "cleared: RegCreateKeyExW sub again", RegCreateKeyExW(h, L"sub", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &again, NULL));
    W(s, "cleared: the old subkey handle RegQueryInfoKeyW", info(sub));
    W(s, "cleared: the new subkey handle RegQueryInfoKeyW", info(again));
    RegCloseKey(again);
    RegCloseKey(sub);
    RegCloseKey(deep);
    RegCloseKey(h);
    RegDeleteTreeW(base, L"k4b");
    RegCloseKey(base);
}

/* A key deleted in a transaction. */
static void by_transaction(void) {
    const char *s = "transaction";
    HKEY base = open_base(), h, in = NULL, by_name = NULL;
    HANDLE t;

    /* Committed: a handle from outside the transaction. */
    h = make(L"k5", 0);
    t = CreateTransaction(NULL, NULL, 0, 0, 0, 0, NULL);
    printf("%s CreateTransaction: %s\n", s, t != INVALID_HANDLE_VALUE ? "made" : "none");
    W(s, "RegDeleteKeyTransactedW k5", RegDeleteKeyTransactedW(base, L"k5", 0, 0, t, NULL));
    W(s, "before the commit: outside handle RegQueryInfoKeyW", info(h));
    W(s, "before the commit: RegOpenKeyExW by name", RegOpenKeyExW(base, L"k5", 0, KEY_READ, &by_name));
    if (by_name) RegCloseKey(by_name);
    by_name = NULL;
    W(s, "before the commit: RegOpenKeyTransactedW by name", RegOpenKeyTransactedW(base, L"k5", 0, KEY_READ, &by_name, t, NULL));
    if (by_name) RegCloseKey(by_name);
    by_name = NULL;
    printf("%s CommitTransaction: %d\n", s, CommitTransaction(t));
    W(s, "after the commit: outside handle RegQueryInfoKeyW", info(h));
    W(s, "after the commit: RegOpenKeyExW by name", RegOpenKeyExW(base, L"k5", 0, KEY_READ, &by_name));
    if (by_name) RegCloseKey(by_name);
    by_name = NULL;
    W(s, "after the commit: outside handle RegCloseKey", RegCloseKey(h));
    CloseHandle(t);

    /* Committed: a handle opened in the transaction. */
    h = make(L"k6", 0);
    RegCloseKey(h);
    t = CreateTransaction(NULL, NULL, 0, 0, 0, 0, NULL);
    W(s, "RegOpenKeyTransactedW k6", RegOpenKeyTransactedW(base, L"k6", 0, KEY_ALL_ACCESS, &in, t, NULL));
    W(s, "RegDeleteKeyTransactedW k6", RegDeleteKeyTransactedW(base, L"k6", 0, 0, t, NULL));
    W(s, "before the commit: inside handle RegQueryInfoKeyW", info(in));
    printf("%s CommitTransaction: %d\n", s, CommitTransaction(t));
    W(s, "after the commit: inside handle RegQueryInfoKeyW", info(in));
    W(s, "after the commit: inside handle RegCloseKey", RegCloseKey(in));
    CloseHandle(t);
    in = NULL;

    /* Rolled back. */
    h = make(L"k7", 0);
    t = CreateTransaction(NULL, NULL, 0, 0, 0, 0, NULL);
    W(s, "RegDeleteKeyTransactedW k7", RegDeleteKeyTransactedW(base, L"k7", 0, 0, t, NULL));
    printf("%s RollbackTransaction: %d\n", s, RollbackTransaction(t));
    W(s, "after the rollback: outside handle RegQueryInfoKeyW", info(h));
    W(s, "after the rollback: RegOpenKeyExW by name", RegOpenKeyExW(base, L"k7", 0, KEY_READ, &by_name));
    if (by_name) RegCloseKey(by_name);
    by_name = NULL;
    RegCloseKey(h);
    CloseHandle(t);
    RegDeleteKeyW(base, L"k7");

    /* Deleted outside while a transaction has it open. */
    h = make(L"k8", 0);
    RegCloseKey(h);
    t = CreateTransaction(NULL, NULL, 0, 0, 0, 0, NULL);
    W(s, "RegOpenKeyTransactedW k8", RegOpenKeyTransactedW(base, L"k8", 0, KEY_ALL_ACCESS, &in, t, NULL));
    W(s, "RegDeleteKeyW k8 outside", RegDeleteKeyW(base, L"k8"));
    W(s, "deleted outside: inside handle RegQueryInfoKeyW", info(in));
    printf("%s RollbackTransaction: %d\n", s, RollbackTransaction(t));
    W(s, "deleted outside, rolled back: inside handle RegQueryInfoKeyW", info(in));
    if (in) RegCloseKey(in);
    CloseHandle(t);
    RegDeleteKeyW(base, L"k8");
    RegCloseKey(base);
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
        printf("process: not started, %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 20000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

/* Another process: one that inherits the handle of a key deleted here,
 * and one that deletes a key this process has open. */
static void by_process(void) {
    const char *s = "process";
    HKEY base = open_base(), h = NULL;
    SECURITY_ATTRIBUTES sa;
    wchar_t arguments[80];
    DWORD one = 1;

    sa.nLength = sizeof sa;
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    RegCreateKeyExW(base, L"k9", 0, NULL, 0, KEY_ALL_ACCESS, &sa, &h, NULL);
    RegSetValueExW(h, L"v", 0, REG_DWORD, (const BYTE *)&one, 4);
    W(s, "RegDeleteKeyW k9", RegDeleteKeyW(base, L"k9"));
    swprintf(arguments, 80, L"inherited %llx", (unsigned long long)(ULONG_PTR)h);
    run(arguments);
    W(s, "here RegQueryInfoKeyW", info(h));
    RegCloseKey(h);

    h = make(L"k10", 0);
    run(L"deleter");
    W(s, "deleted there: RegQueryInfoKeyW here", info(h));
    W(s, "deleted there: RegSetValueExW here", RegSetValueExW(h, L"w", 0, REG_DWORD, (const BYTE *)&one, 4));
    W(s, "deleted there: RegCloseKey here", RegCloseKey(h));
    RegCloseKey(base);
}

static int child(int argc, char **argv) {
    const char *s = "process";
    if (!strcmp(argv[1], "inherited") && argc > 2) {
        HKEY h = (HKEY)(ULONG_PTR)_strtoui64(argv[2], NULL, 16);
        DWORD one = 1;
        W(s, "inherited: RegQueryInfoKeyW there", info(h));
        W(s, "inherited: RegSetValueExW there", RegSetValueExW(h, L"w", 0, REG_DWORD, (const BYTE *)&one, 4));
        W(s, "inherited: RegCloseKey there", RegCloseKey(h));
    } else if (!strcmp(argv[1], "deleter")) {
        W(s, "deleted there: RegDeleteKeyW k10", RegDeleteKeyW(HKEY_CURRENT_USER, BASE L"\\k10"));
    }
    fflush(stdout);
    return 0;
}

/* HKEY_CLASSES_ROOT's merged view, the user's classes only. Nothing is
 * written through the handle HKEY_CLASSES_ROOT gave. */
static void by_classes(void) {
    const char *s = "classes";
    HKEY user = NULL, merged = NULL, user2 = NULL, merged2 = NULL;
    DWORD one = 1;

    RegCreateKeyExW(HKEY_CURRENT_USER, CLS, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &user, NULL);
    RegSetValueExW(user, L"v", 0, REG_DWORD, (const BYTE *)&one, 4);
    W(s, "RegOpenKeyExW through HKEY_CLASSES_ROOT", RegOpenKeyExW(HKEY_CLASSES_ROOT, L"OTW2209.cls", 0, KEY_READ, &merged));
    W(s, "RegDeleteKeyW the user's", RegDeleteKeyW(HKEY_CURRENT_USER, CLS));
    reads("classes merged", merged);
    W(s, "merged RegCloseKey", RegCloseKey(merged));
    W(s, "the user's handle RegQueryInfoKeyW", info(user));
    RegCloseKey(user);

    /* Deleted through HKEY_CLASSES_ROOT: the user's handle. */
    RegCreateKeyExW(HKEY_CURRENT_USER, CLS2, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &user2, NULL);
    RegOpenKeyExW(HKEY_CLASSES_ROOT, L"OTW2209.cls2", 0, KEY_READ, &merged2);
    W(s, "RegDeleteKeyW through HKEY_CLASSES_ROOT", RegDeleteKeyW(HKEY_CLASSES_ROOT, L"OTW2209.cls2"));
    W(s, "deleted through the root: the user's handle RegQueryInfoKeyW", info(user2));
    W(s, "deleted through the root: merged RegQueryInfoKeyW", info(merged2));
    W(s, "deleted through the root: gone from the user's", RegOpenKeyExW(HKEY_CURRENT_USER, CLS2, 0, KEY_READ, &user));
    RegCloseKey(user2);
    RegCloseKey(merged2);
}

/* The 32- and the 64-bit view of a class key of the user's. */
static void by_view(void) {
    const char *s = "views";
    HKEY k32 = NULL, k64 = NULL, direct = NULL;
    DWORD d32 = 0, d64 = 0, one = 1;

    W(s, "RegCreateKeyExW 64-bit view", RegCreateKeyExW(HKEY_CURRENT_USER, CLSID_KEY, 0, NULL, 0, KEY_ALL_ACCESS | KEY_WOW64_64KEY, NULL, &k64, &d64));
    W(s, "RegCreateKeyExW 32-bit view", RegCreateKeyExW(HKEY_CURRENT_USER, CLSID_KEY, 0, NULL, 0, KEY_ALL_ACCESS | KEY_WOW64_32KEY, NULL, &k32, &d32));
    printf("%s dispositions: 64-bit %lu, 32-bit %lu\n", s, d64, d32);
    RegSetValueExW(k32, L"v", 0, REG_DWORD, (const BYTE *)&one, 4);
    W(s, "the 32-bit view's key under WOW6432Node", RegOpenKeyExW(HKEY_CURRENT_USER, CLSID_KEY32, 0, KEY_READ | KEY_WOW64_64KEY, &direct));
    W(s, "RegDeleteKeyExW 32-bit view", RegDeleteKeyExW(HKEY_CURRENT_USER, CLSID_KEY, KEY_WOW64_32KEY, 0));
    W(s, "32-bit view's handle RegQueryInfoKeyW", info(k32));
    W(s, "64-bit view's handle RegQueryInfoKeyW", info(k64));
    if (direct) W(s, "the handle through WOW6432Node RegQueryInfoKeyW", info(direct));
    W(s, "RegDeleteKeyExW 64-bit view", RegDeleteKeyExW(HKEY_CURRENT_USER, CLSID_KEY, KEY_WOW64_64KEY, 0));
    W(s, "64-bit view's handle RegQueryInfoKeyW after", info(k64));
    W(s, "32-bit view's handle RegSetValueExW", RegSetValueExW(k32, L"w", 0, REG_DWORD, (const BYTE *)&one, 4));
    W(s, "32-bit view's handle RegCloseKey", RegCloseKey(k32));
    RegCloseKey(k64);
    if (direct) RegCloseKey(direct);
}

int main(int argc, char **argv) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    HKEY live, none = (HKEY)(ULONG_PTR)0x12344;

    nt_query_key = (QueryKeyFn)GetProcAddress(ntdll, "NtQueryKey");
    nt_enum_key = (EnumFn)GetProcAddress(ntdll, "NtEnumerateKey");
    nt_enum_value = (EnumFn)GetProcAddress(ntdll, "NtEnumerateValueKey");
    nt_query_value = (QueryValueFn)GetProcAddress(ntdll, "NtQueryValueKey");
    nt_set_value = (SetValueFn)GetProcAddress(ntdll, "NtSetValueKey");
    nt_delete_value = (DeleteValueFn)GetProcAddress(ntdll, "NtDeleteValueKey");
    nt_delete_key = (HandleFn)GetProcAddress(ntdll, "NtDeleteKey");
    nt_flush_key = (HandleFn)GetProcAddress(ntdll, "NtFlushKey");
    nt_open_key = (OpenKeyFn)GetProcAddress(ntdll, "NtOpenKey");
    nt_create_key = (CreateKeyFn)GetProcAddress(ntdll, "NtCreateKey");
    nt_notify = (NotifyFn)GetProcAddress(ntdll, "NtNotifyChangeKey");
    nt_query_object = (QueryObjectFn)GetProcAddress(ntdll, "NtQueryObject");

    if (argc > 1) return child(argc, argv);

    printf("pointer size: %u\n", (unsigned)sizeof(void *));
    cleanup();
    /* A key that is there, and a handle that is none, beside the deleted. */
    live = make(L"live", 1);
    all("live", live);
    RegCloseKey(live);
    reads("no handle", none);
    W("no handle", "RegSetValueExW w", RegSetValueExW(none, L"w", 0, REG_DWORD, (const BYTE *)&none, 4));
    W("no handle", "RegCloseKey", RegCloseKey(none));
    fflush(stdout);
    through_parent();
    fflush(stdout);
    through_itself();
    fflush(stdout);
    by_ntdll();
    fflush(stdout);
    by_tree();
    fflush(stdout);
    by_transaction();
    fflush(stdout);
    by_process();
    fflush(stdout);
    by_classes();
    fflush(stdout);
    by_view();
    cleanup();
    {
        HKEY left = NULL;
        W("cleanup", "the probe's key is gone", RegOpenKeyExW(HKEY_CURRENT_USER, BASE, 0, KEY_READ, &left));
    }
    printf("done\n");
    return 0;
}
