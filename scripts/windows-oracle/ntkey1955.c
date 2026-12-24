/* NTDLL's key value calls as the MSYS2 runtime makes them (#1955):
 * NtQueryValueKey and NtEnumerateValueKey for every KEY_VALUE_*
 * information class, NtQueryKey and NtEnumerateKey for the KEY_*
 * classes, each at a range of buffer sizes: the status, ResultLength
 * and the bytes written.
 *
 * Built: cl /nologo /W3 ntkey1955.c advapi32.lib
 * Prints one line per call:
 *   `FN CLASS NAME len=L -> st=0xSTATUS res=R out=HEX`
 * HEX the buffer's first L+4 bytes (filled with CC first), times (a key's
 * LastWriteTime) shown as `T` bytes.
 */
#include <windows.h>
#include <stdio.h>

typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef LONG(NTAPI *QueryValue)(HANDLE, USTR *, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *EnumValue)(HANDLE, ULONG, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *QueryKey)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *EnumKey)(HANDLE, ULONG, ULONG, PVOID, ULONG, PULONG);

static QueryValue query_value;
static EnumValue enum_value;
static QueryKey query_key;
static EnumKey enum_key;

static __declspec(align(16)) unsigned char buf[600];

/* Bytes [time, time + 8) are a LastWriteTime (-1: none). */
static void show(LONG st, ULONG res, ULONG len, int time)
{
    ULONG i, n = len + 4;
    if (n > sizeof buf) n = sizeof buf;
    printf(" -> st=0x%08lX res=%lu out=", (unsigned long)st, res);
    for (i = 0; i < n; i++) {
        if (time >= 0 && i >= (ULONG)time && i < (ULONG)time + 8 && buf[i] != 0xCC) printf("T");
        else printf("%02X", buf[i]);
        if (i + 1 == len) printf("|");
    }
    printf("\n");
}

static void qv(HANDLE key, const WCHAR *name, ULONG cls, ULONG len)
{
    USTR u;
    ULONG res = 0xDEAD;
    LONG st;
    u.Length = u.MaximumLength = (USHORT)(lstrlenW(name) * 2);
    u.Buffer = (PWSTR)name;
    memset(buf, 0xCC, sizeof buf);
    st = query_value(key, &u, cls, buf, len, &res);
    printf("qv %lu '%ls' len=%lu", cls, name, len);
    show(st, res, len, -1);
}

static void ev(HANDLE key, ULONG index, ULONG cls, ULONG len)
{
    ULONG res = 0xDEAD;
    LONG st;
    memset(buf, 0xCC, sizeof buf);
    st = enum_value(key, index, cls, buf, len, &res);
    printf("ev %lu #%lu len=%lu", cls, index, len);
    show(st, res, len, -1);
}

static void qk(HANDLE key, ULONG cls, ULONG len)
{
    ULONG res = 0xDEAD;
    LONG st;
    memset(buf, 0xCC, sizeof buf);
    st = query_key(key, cls, buf, len, &res);
    printf("qk %lu len=%lu", cls, len);
    /* KeyBasic, Node, Full, Cached: LastWriteTime first. */
    show(st, res, len, cls == 3 || cls >= 5 ? -1 : 0);
}

static void ek(HANDLE key, ULONG index, ULONG cls, ULONG len)
{
    ULONG res = 0xDEAD;
    LONG st;
    memset(buf, 0xCC, sizeof buf);
    st = enum_key(key, index, cls, buf, len, &res);
    printf("ek %lu #%lu len=%lu", cls, index, len);
    show(st, res, len, cls == 3 ? -1 : 0);
}

/* Every size from 0 to the whole answer and two past it. */
static void sizes_qv(HANDLE key, const WCHAR *name, ULONG cls)
{
    ULONG res = 0, len;
    USTR u;
    u.Length = u.MaximumLength = (USHORT)(lstrlenW(name) * 2);
    u.Buffer = (PWSTR)name;
    query_value(key, &u, cls, buf, sizeof buf, &res);
    for (len = 0; len <= res + 2 && len < sizeof buf - 8; len++) qv(key, name, cls, len);
}

int main(void)
{
    HMODULE nt = GetModuleHandleW(L"ntdll.dll");
    HKEY key, sub;
    DWORD dw = 0x12345678, cls;
    BYTE bin[5] = {1, 2, 3, 4, 5};
    ULONG res;
    LONG st;
    query_value = (QueryValue)GetProcAddress(nt, "NtQueryValueKey");
    enum_value = (EnumValue)GetProcAddress(nt, "NtEnumerateValueKey");
    query_key = (QueryKey)GetProcAddress(nt, "NtQueryKey");
    enum_key = (EnumKey)GetProcAddress(nt, "NtEnumerateKey");
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\otw1955");
    if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\otw1955", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL)) return 1;
    RegCreateKeyExW(key, L"sub", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
    RegCloseKey(sub);
    RegCreateKeyExW(key, L"second", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
    RegCloseKey(sub);
    RegSetValueExW(key, L"sz", 0, REG_SZ, (const BYTE *)L"abc", 8);
    RegSetValueExW(key, L"dw", 0, REG_DWORD, (const BYTE *)&dw, 4);
    RegSetValueExW(key, L"bin", 0, REG_BINARY, bin, 5);
    RegSetValueExW(key, L"", 0, REG_SZ, (const BYTE *)L"d", 4);
    RegSetValueExW(key, L"empty", 0, REG_BINARY, bin, 0);

    /* Each class, each size, on a string; a dword and an odd-sized
     * binary whole and short; the default value, an empty one. */
    for (cls = 0; cls <= 4; cls++) sizes_qv((HANDLE)key, L"sz", cls);
    for (cls = 0; cls <= 4; cls++) {
        qv((HANDLE)key, L"dw", cls, 100);
        qv((HANDLE)key, L"bin", cls, 100);
        qv((HANDLE)key, L"bin", cls, 13);
        qv((HANDLE)key, L"", cls, 100);
        qv((HANDLE)key, L"empty", cls, 100);
        qv((HANDLE)key, L"DW", cls, 100);
    }
    /* A missing value; at size 0; a bad class. */
    qv((HANDLE)key, L"missing", 2, 100);
    qv((HANDLE)key, L"missing", 2, 0);
    qv((HANDLE)key, L"sz", 5, 100);
    qv((HANDLE)key, L"sz", 9, 100);
    /* No ResultLength pointer; no buffer. */
    {
        USTR u = {4, 4, L"sz"};
        memset(buf, 0xCC, sizeof buf);
        __try {
            st = query_value((HANDLE)key, &u, 2, buf, 100, NULL);
            printf("qv 2 'sz' noresult -> st=0x%08lX\n", (unsigned long)st);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("qv 2 'sz' noresult -> exception 0x%08lX\n", GetExceptionCode());
        }
        res = 0xDEAD;
        st = query_value((HANDLE)key, &u, 2, NULL, 0, &res);
        printf("qv 2 'sz' nobuffer -> st=0x%08lX res=%lu\n", (unsigned long)st, res);
        res = 0xDEAD;
        st = query_value((HANDLE)key, &u, 2, NULL, 100, &res);
        printf("qv 2 'sz' nobuffer100 -> st=0x%08lX res=%lu\n", (unsigned long)st, res);
        res = 0xDEAD;
        st = query_value((HANDLE)(ULONG_PTR)0x1234, &u, 2, buf, 100, &res);
        printf("qv 2 'sz' badhandle -> st=0x%08lX res=%lu\n", (unsigned long)st, res);
        res = 0xDEAD;
        st = query_value(HKEY_CURRENT_USER, &u, 2, buf, 100, &res);
        printf("qv 2 'sz' hkcu -> st=0x%08lX res=%lu\n", (unsigned long)st, res);
    }
    /* NtEnumerateValueKey: every index (and one past), each class. */
    for (cls = 0; cls <= 4; cls++) {
        DWORD i;
        for (i = 0; i <= 5; i++) ev((HANDLE)key, i, cls, 100);
        ev((HANDLE)key, 0, cls, 0);
        ev((HANDLE)key, 0, cls, 13);
        ev((HANDLE)key, 0, cls, 20);
    }
    /* NtQueryKey: each class, sizes. */
    for (cls = 0; cls <= 7; cls++) {
        ULONG len, all = 0;
        st = query_key((HANDLE)key, cls, buf, sizeof buf, &all);
        if (st < 0 && st != (LONG)0x80000005) { qk((HANDLE)key, cls, 100); continue; }
        for (len = 0; len <= all + 2 && len < sizeof buf - 8; len++) qk((HANDLE)key, cls, len);
    }
    /* NtEnumerateKey: each class, each index. */
    for (cls = 0; cls <= 3; cls++) {
        DWORD i;
        for (i = 0; i <= 2; i++) ek((HANDLE)key, i, cls, 200);
        ek((HANDLE)key, 0, cls, 0);
        ek((HANDLE)key, 0, cls, 17);
    }
    RegCloseKey(key);
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\otw1955");
    return 0;
}
