/* What Windows answers for the MPR.DLL calls Total Commander looks up at
 * start (#1903): WNetOpenEnumA/W, WNetEnumResourceA/W, WNetCloseEnum,
 * WNetGetUserA/W and WNetDisconnectDialog, on a machine with no drive
 * mapped.
 *
 * - open-*: WNetOpenEnum's result and whether it gave a handle, for each
 *   scope (connected, globalnet, remembered, context, recent), type and
 *   usage, and bad arguments.
 * - enum-*: WNetEnumResource's result, count and size, and each entry's
 *   scope, type, display type, usage and strings; a buffer too small,
 *   a count of 0, the call after the last entry, a closed handle.
 * - close-*: WNetCloseEnum of a handle, of NULL.
 * - user-*: WNetGetUser's result and length for each name and buffer
 *   size; the name only as whether it is GetUserName's.
 * - dlg-*: WNetDisconnectDialog with bad types (in a thread, given 3 s).
 *
 * Each result is followed by GetLastError.
 *
 * cl /nologo /W3 /MT mpr1903.c mpr.lib advapi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <winnetwk.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static void showw(const wchar_t *s) {
    if (!s) { printf("NULL"); return; }
    putchar('"');
    for (int i = 0; s[i]; i++) {
        wchar_t c = s[i];
        if (c == '\\') printf("\\\\");
        else if (c < 32 || c > 126) printf("\\u%04x", c);
        else putchar((char)c);
    }
    putchar('"');
}

static void showa(const char *s) {
    if (!s) { printf("NULL"); return; }
    putchar('"');
    for (int i = 0; s[i]; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c == '\\') printf("\\\\");
        else if (c < 32 || c > 126) printf("\\x%02x", c);
        else putchar((char)c);
    }
    putchar('"');
}

/* Where a string pointer of an entry lies: in the buffer (its offset), NULL, or elsewhere. */
static void where(const void *p, const void *buf, DWORD size) {
    const char *c = (const char *)p, *b = (const char *)buf;
    if (!p) printf(" @NULL");
    else if (c >= b && c < b + size) printf(" @%u", (unsigned)(c - b));
    else printf(" @outside");
}

static void entriesw(const char *tag, NETRESOURCEW *r, DWORD count, DWORD size) {
    for (DWORD i = 0; i < count; i++) {
        printf("%s[%u] scope=%u type=%u display=%u usage=%#x local=", tag, (unsigned)i, (unsigned)r[i].dwScope,
            (unsigned)r[i].dwType, (unsigned)r[i].dwDisplayType, (unsigned)r[i].dwUsage);
        showw(r[i].lpLocalName); where(r[i].lpLocalName, r, size);
        printf(" remote="); showw(r[i].lpRemoteName); where(r[i].lpRemoteName, r, size);
        printf(" comment="); showw(r[i].lpComment); where(r[i].lpComment, r, size);
        printf(" provider="); showw(r[i].lpProvider); where(r[i].lpProvider, r, size);
        printf("\n");
    }
}

static void entriesa(const char *tag, NETRESOURCEA *r, DWORD count, DWORD size) {
    for (DWORD i = 0; i < count; i++) {
        printf("%s[%u] scope=%u type=%u display=%u usage=%#x local=", tag, (unsigned)i, (unsigned)r[i].dwScope,
            (unsigned)r[i].dwType, (unsigned)r[i].dwDisplayType, (unsigned)r[i].dwUsage);
        showa(r[i].lpLocalName); where(r[i].lpLocalName, r, size);
        printf(" remote="); showa(r[i].lpRemoteName); where(r[i].lpRemoteName, r, size);
        printf(" comment="); showa(r[i].lpComment); where(r[i].lpComment, r, size);
        printf(" provider="); showa(r[i].lpProvider); where(r[i].lpProvider, r, size);
        printf("\n");
    }
}

static DWORD le(void) { return GetLastError(); }

/* Open with (scope, type, usage, resource), enumerate to the end with a
 * big buffer, close. */
static void walkw(const char *tag, DWORD scope, DWORD type, DWORD usage, NETRESOURCEW *start) {
    HANDLE h = (HANDLE)(ULONG_PTR)0xDEAD;
    SetLastError(0xBEEF);
    DWORD r = WNetOpenEnumW(scope, type, usage, start, &h);
    DWORD e = le();
    printf("open-%s-w scope=%u type=%u usage=%#x -> %u le=%u handle=%s\n", tag, (unsigned)scope, (unsigned)type,
        (unsigned)usage, (unsigned)r, (unsigned)e,
        h == (HANDLE)(ULONG_PTR)0xDEAD ? "untouched" : h ? "nonzero" : "NULL");
    if (r != NO_ERROR) return;
    static BYTE buf[65536];
    for (int round = 0; round < 6; round++) {
        DWORD count = (DWORD)-1, size = sizeof buf;
        memset(buf, 0xCC, sizeof buf);
        SetLastError(0xBEEF);
        DWORD q = WNetEnumResourceW(h, &count, buf, &size);
        e = le();
        printf("enum-%s-w round=%d -> %u le=%u count=%u size=%u\n", tag, round, (unsigned)q, (unsigned)e, (unsigned)count, (unsigned)size);
        if (q != NO_ERROR) break;
        entriesw("enum-entry-w", (NETRESOURCEW *)buf, count, sizeof buf);
    }
    SetLastError(0xBEEF);
    r = WNetCloseEnum(h);
    printf("close-%s-w -> %u le=%u\n", tag, (unsigned)r, (unsigned)le());
}

static void walka(const char *tag, DWORD scope, DWORD type, DWORD usage) {
    HANDLE h = (HANDLE)(ULONG_PTR)0xDEAD;
    SetLastError(0xBEEF);
    DWORD r = WNetOpenEnumA(scope, type, usage, NULL, &h);
    DWORD e = le();
    printf("open-%s-a scope=%u type=%u usage=%#x -> %u le=%u handle=%s\n", tag, (unsigned)scope, (unsigned)type,
        (unsigned)usage, (unsigned)r, (unsigned)e,
        h == (HANDLE)(ULONG_PTR)0xDEAD ? "untouched" : h ? "nonzero" : "NULL");
    if (r != NO_ERROR) return;
    static BYTE buf[65536];
    for (int round = 0; round < 6; round++) {
        DWORD count = (DWORD)-1, size = sizeof buf;
        SetLastError(0xBEEF);
        DWORD q = WNetEnumResourceA(h, &count, buf, &size);
        e = le();
        printf("enum-%s-a round=%d -> %u le=%u count=%u size=%u\n", tag, round, (unsigned)q, (unsigned)e, (unsigned)count, (unsigned)size);
        if (q != NO_ERROR) break;
        entriesa("enum-entry-a", (NETRESOURCEA *)buf, count, sizeof buf);
    }
    r = WNetCloseEnum(h);
    printf("close-%s-a -> %u\n", tag, (unsigned)r);
}

static DWORD WINAPI dialog(LPVOID type) {
    SetLastError(0xBEEF);
    DWORD r = WNetDisconnectDialog(NULL, (DWORD)(ULONG_PTR)type);
    printf("dlg type=%u -> %u le=%u\n", (unsigned)(ULONG_PTR)type, (unsigned)r, (unsigned)le());
    fflush(stdout);
    return 0;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("ptr=%u sizeof(NETRESOURCEW)=%u sizeof(NETRESOURCEA)=%u\n", (unsigned)sizeof(void *),
        (unsigned)sizeof(NETRESOURCEW), (unsigned)sizeof(NETRESOURCEA));

    /* Scopes, types, usages. */
    walkw("connected", RESOURCE_CONNECTED, RESOURCETYPE_ANY, 0, NULL);
    walkw("connected-disk", RESOURCE_CONNECTED, RESOURCETYPE_DISK, 0, NULL);
    walkw("connected-print", RESOURCE_CONNECTED, RESOURCETYPE_PRINT, 0, NULL);
    walkw("connected-usage", RESOURCE_CONNECTED, RESOURCETYPE_ANY, RESOURCEUSAGE_CONNECTABLE, NULL);
    walkw("remembered", RESOURCE_REMEMBERED, RESOURCETYPE_ANY, 0, NULL);
    walkw("remembered-disk", RESOURCE_REMEMBERED, RESOURCETYPE_DISK, 0, NULL);
    walkw("globalnet", RESOURCE_GLOBALNET, RESOURCETYPE_ANY, 0, NULL);
    walkw("globalnet-disk", RESOURCE_GLOBALNET, RESOURCETYPE_DISK, RESOURCEUSAGE_CONTAINER, NULL);
    walkw("globalnet-all", RESOURCE_GLOBALNET, RESOURCETYPE_ANY, RESOURCEUSAGE_ALL, NULL);
    walkw("context", RESOURCE_CONTEXT, RESOURCETYPE_ANY, 0, NULL);
    walkw("context-disk", RESOURCE_CONTEXT, RESOURCETYPE_DISK, 0, NULL);
    walkw("recent", 4 /* RESOURCE_RECENT */, RESOURCETYPE_ANY, 0, NULL);
    walkw("scope0", 0, RESOURCETYPE_ANY, 0, NULL);
    walkw("scope9", 9, RESOURCETYPE_ANY, 0, NULL);
    walkw("type9", RESOURCE_CONNECTED, 9, 0, NULL);
    walkw("usage-bad", RESOURCE_GLOBALNET, RESOURCETYPE_ANY, 0x100, NULL);
    {
        NETRESOURCEW start = {0};
        start.dwScope = RESOURCE_GLOBALNET;
        start.dwUsage = RESOURCEUSAGE_CONTAINER;
        start.lpRemoteName = L"\\\\localhost";
        walkw("globalnet-localhost", RESOURCE_GLOBALNET, RESOURCETYPE_DISK, 0, &start);
        start.lpRemoteName = L"\\\\nosuchhost1903";
        walkw("globalnet-nosuch", RESOURCE_GLOBALNET, RESOURCETYPE_DISK, 0, &start);
        start.lpRemoteName = NULL;
        start.lpProvider = L"Microsoft Windows Network";
        walkw("globalnet-provider", RESOURCE_GLOBALNET, RESOURCETYPE_DISK, 0, &start);
    }
    {
        SetLastError(0xBEEF);
        DWORD r = WNetOpenEnumW(RESOURCE_CONNECTED, RESOURCETYPE_ANY, 0, NULL, NULL);
        printf("open-nullhandle -> %u le=%u\n", (unsigned)r, (unsigned)le());
    }
    walka("connected", RESOURCE_CONNECTED, RESOURCETYPE_ANY, 0);
    walka("remembered", RESOURCE_REMEMBERED, RESOURCETYPE_ANY, 0);
    walka("globalnet", RESOURCE_GLOBALNET, RESOURCETYPE_ANY, 0);
    walka("context", RESOURCE_CONTEXT, RESOURCETYPE_ANY, 0);

    /* Small buffers, a count of 0, NULL arguments, closed handles. */
    {
        HANDLE h = NULL;
        DWORD r = WNetOpenEnumW(RESOURCE_CONTEXT, RESOURCETYPE_ANY, 0, NULL, &h);
        printf("open-small -> %u\n", (unsigned)r);
        if (r == NO_ERROR) {
            BYTE buf[64];
            DWORD count = (DWORD)-1, size = 8;
            SetLastError(0xBEEF);
            DWORD q = WNetEnumResourceW(h, &count, buf, &size);
            printf("enum-small size8 -> %u le=%u count=%u size=%u\n", (unsigned)q, (unsigned)le(), (unsigned)count, (unsigned)size);
            count = 0; size = sizeof buf;
            SetLastError(0xBEEF);
            q = WNetEnumResourceW(h, &count, buf, &size);
            printf("enum-small count0 -> %u le=%u count=%u size=%u\n", (unsigned)q, (unsigned)le(), (unsigned)count, (unsigned)size);
            count = (DWORD)-1; size = sizeof buf;
            SetLastError(0xBEEF);
            q = WNetEnumResourceW(h, &count, NULL, &size);
            printf("enum-small nullbuf -> %u le=%u count=%u size=%u\n", (unsigned)q, (unsigned)le(), (unsigned)count, (unsigned)size);
            SetLastError(0xBEEF);
            q = WNetEnumResourceW(h, NULL, buf, &size);
            printf("enum-small nullcount -> %u le=%u\n", (unsigned)q, (unsigned)le());
            SetLastError(0xBEEF);
            q = WNetEnumResourceW(h, &count, buf, NULL);
            printf("enum-small nullsize -> %u le=%u\n", (unsigned)q, (unsigned)le());
            static BYTE big[65536];
            count = 1; size = sizeof big;
            SetLastError(0xBEEF);
            q = WNetEnumResourceW(h, &count, big, &size);
            printf("enum-small count1 -> %u le=%u count=%u size=%u\n", (unsigned)q, (unsigned)le(), (unsigned)count, (unsigned)size);
            SetLastError(0xBEEF);
            r = WNetCloseEnum(h);
            printf("close-once -> %u le=%u\n", (unsigned)r, (unsigned)le());
            count = (DWORD)-1; size = sizeof big;
            SetLastError(0xBEEF);
            q = WNetEnumResourceW(h, &count, big, &size);
            printf("enum-closed -> %u le=%u\n", (unsigned)q, (unsigned)le());
            /* (A second WNetCloseEnum of it corrupts the heap: 0xC0000374.) */
        }
        SetLastError(0xBEEF);
        DWORD r2 = WNetCloseEnum(NULL);
        printf("close-null -> %u le=%u\n", (unsigned)r2, (unsigned)le());
        DWORD count = (DWORD)-1, size = 64;
        BYTE buf[64];
        SetLastError(0xBEEF);
        r2 = WNetEnumResourceW(NULL, &count, buf, &size);
        printf("enum-null -> %u le=%u\n", (unsigned)r2, (unsigned)le());
    }

    /* WNetGetUser. */
    {
        wchar_t me[256] = L"";
        DWORD mine = 256;
        GetUserNameW(me, &mine);
        const wchar_t *names[] = { NULL, L"", L"C:", L"C:\\", L"Z:", L"\\\\localhost\\nosuch", L"nonsense" };
        const char *labels[] = { "NULL", "empty", "C:", "C:\\", "Z:", "unc", "nonsense" };
        for (int i = 0; i < 7; i++) {
            wchar_t out[256];
            DWORD length = 256;
            wmemset(out, L'#', 256);
            SetLastError(0xBEEF);
            DWORD r = WNetGetUserW(names[i], out, &length);
            DWORD e = le();
            printf("user-w %s len256 -> %u le=%u length=%u same=%d outlen=%u\n", labels[i], (unsigned)r, (unsigned)e,
                (unsigned)length, r == NO_ERROR && wcscmp(out, me) == 0, r == NO_ERROR ? (unsigned)wcslen(out) : 0u);
            length = 1;
            out[0] = L'#';
            SetLastError(0xBEEF);
            r = WNetGetUserW(names[i], out, &length);
            printf("user-w %s len1 -> %u le=%u length=%u first=%#x\n", labels[i], (unsigned)r, (unsigned)le(), (unsigned)length, (unsigned)out[0]);
            length = 0;
            SetLastError(0xBEEF);
            r = WNetGetUserW(names[i], NULL, &length);
            printf("user-w %s nullbuf -> %u le=%u length=%u\n", labels[i], (unsigned)r, (unsigned)le(), (unsigned)length);
        }
        printf("user-mylen %u\n", (unsigned)wcslen(me));
        char mea[256] = "";
        DWORD minea = 256;
        GetUserNameA(mea, &minea);
        char out[256];
        DWORD length = 256;
        SetLastError(0xBEEF);
        DWORD r = WNetGetUserA(NULL, out, &length);
        printf("user-a NULL len256 -> %u le=%u length=%u same=%d\n", (unsigned)r, (unsigned)le(), (unsigned)length,
            r == NO_ERROR && strcmp(out, mea) == 0);
        length = 2;
        SetLastError(0xBEEF);
        r = WNetGetUserA(NULL, out, &length);
        printf("user-a NULL len2 -> %u le=%u length=%u\n", (unsigned)r, (unsigned)le(), (unsigned)length);
        SetLastError(0xBEEF);
        r = WNetGetUserW(NULL, out, NULL);
        printf("user-w nulllength -> %u le=%u\n", (unsigned)r, (unsigned)le());
    }

    /* WNetDisconnectDialog with types that should show nothing. */
    {
        DWORD types[] = { 0, 9, RESOURCETYPE_PRINT };
        for (int i = 0; i < 3; i++) {
            HANDLE t = CreateThread(NULL, 0, dialog, (LPVOID)(ULONG_PTR)types[i], 0, NULL);
            if (WaitForSingleObject(t, 3000) != WAIT_OBJECT_0) {
                printf("dlg type=%u -> still running after 3 s (a dialog)\n", (unsigned)types[i]);
            }
        }
    }
    printf("done\n");
    ExitProcess(0);
}
