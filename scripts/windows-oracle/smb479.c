// What Windows answers for network shares (#479): GetDriveType, the WNet
// drive mappings, and the file APIs on \\localhost\smb479 and on a drive
// mapped to it. The workflow (smb479.yml) makes the share C:\smb479share
// and a throwaway local account smb479u whose password is in SMB479_PW.
//
//   cl /nologo /W3 smb479.c mpr.lib netapi32.lib advapi32.lib
//   smb479.exe > out\smb479-api.txt
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <winnetwk.h>
#include <stdio.h>
#include <wchar.h>

#define SHARE L"\\\\localhost\\smb479"

static const wchar_t *password;

// A string with its control characters escaped.
static void show(const wchar_t *s, int n) {
    putchar('"');
    for (int i = 0; n < 0 ? s[i] : i < n; i++) {
        wchar_t c = s[i];
        if (c == '\r') printf("\\r");
        else if (c == '\n') printf("\\n");
        else if (c == '\\') printf("\\\\");
        else if (c < 32 || c > 126) printf("\\u%04x", c);
        else putchar((char)c);
    }
    putchar('"');
}

static void showa(const char *s, int n) {
    putchar('"');
    for (int i = 0; n < 0 ? s[i] : i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c == '\r') printf("\\r");
        else if (c == '\n') printf("\\n");
        else if (c == '\\') printf("\\\\");
        else if (c < 32 || c > 126) printf("\\x%02x", c);
        else putchar((char)c);
    }
    putchar('"');
}

static void drive_type(const wchar_t *path) {
    UINT t = GetDriveTypeW(path);
    printf("GetDriveTypeW ");
    show(path, -1);
    printf(" = %u\n", t);
}

static DWORD add(DWORD type, const wchar_t *local, const wchar_t *remote, const wchar_t *pw, const wchar_t *user, DWORD flags) {
    NETRESOURCEW r = {0};
    r.dwType = type;
    r.lpLocalName = (LPWSTR)local;
    r.lpRemoteName = (LPWSTR)remote;
    DWORD started = GetTickCount();
    DWORD e = WNetAddConnection2W(&r, pw, user, flags);
    printf("WNetAddConnection2W type=%lu local=", type);
    if (local) show(local, -1); else printf("NULL");
    printf(" remote=");
    show(remote, -1);
    printf(" user=");
    if (user) show(user, -1); else printf("NULL");
    printf(" pw=%s flags=%lu = %lu (GetLastError %lu) ms=%lu\n", pw == password ? "right" : pw ? "wrong" : "NULL", flags, e, GetLastError(), GetTickCount() - started);
    return e;
}

static void get_connection(const wchar_t *local, DWORD room) {
    wchar_t buf[300];
    DWORD len = room;
    for (int i = 0; i < 300; i++) buf[i] = 0xCCCC;
    DWORD e = WNetGetConnectionW(local, buf, &len);
    printf("WNetGetConnectionW ");
    show(local, -1);
    printf(" room=%lu = %lu len=%lu", room, e, len);
    if (e == 0) {
        printf(" name=");
        show(buf, -1);
    }
    printf("\n");
}

static void get_connection_a(const char *local, DWORD room) {
    char buf[300];
    DWORD len = room;
    memset(buf, 0xCC, sizeof buf);
    DWORD e = WNetGetConnectionA(local, buf, &len);
    printf("WNetGetConnectionA ");
    showa(local, -1);
    printf(" room=%lu = %lu len=%lu", room, e, len);
    if (e == 0) {
        printf(" name=");
        showa(buf, -1);
    }
    printf("\n");
}

static void cancel(const wchar_t *name, DWORD flags, BOOL force) {
    DWORD e = WNetCancelConnection2W(name, flags, force);
    printf("WNetCancelConnection2W ");
    show(name, -1);
    printf(" flags=%lu force=%d = %lu (GetLastError %lu)\n", flags, force, e, GetLastError());
}

static void last_error(void) {
    DWORD code = 0;
    wchar_t text[256] = {0}, provider[256] = {0};
    DWORD e = WNetGetLastErrorW(&code, text, 256, provider, 256);
    printf("WNetGetLastErrorW = %lu code=%lu text=", e, code);
    show(text, -1);
    printf(" provider=");
    show(provider, -1);
    printf("\n");
}

static void volume(const wchar_t *root) {
    wchar_t label[MAX_PATH + 1] = {0}, fs[MAX_PATH + 1] = {0};
    DWORD serial = 0, maxlen = 0, flags = 0;
    BOOL ok = GetVolumeInformationW(root, label, MAX_PATH + 1, &serial, &maxlen, &flags, fs, MAX_PATH + 1);
    printf("GetVolumeInformationW ");
    show(root, -1);
    printf(" = %d err=%lu label=", ok, ok ? 0 : GetLastError());
    show(label, -1);
    printf(" serial=%08lx maxlen=%lu flags=%08lx fs=", serial, maxlen, flags);
    show(fs, -1);
    printf("\n");
    ULARGE_INTEGER avail, total, free;
    ok = GetDiskFreeSpaceExW(root, &avail, &total, &free);
    printf("GetDiskFreeSpaceExW ");
    show(root, -1);
    printf(" = %d err=%lu avail>0=%d total>0=%d\n", ok, ok ? 0 : GetLastError(), ok && avail.QuadPart > 0, ok && total.QuadPart > 0);
    DWORD spc = 0, bps = 0, nfc = 0, tnc = 0;
    ok = GetDiskFreeSpaceW(root, &spc, &bps, &nfc, &tnc);
    printf("GetDiskFreeSpaceW ");
    show(root, -1);
    printf(" = %d err=%lu sectors/cluster=%lu bytes/sector=%lu\n", ok, ok ? 0 : GetLastError(), spc, bps);
}

static void attributes(const wchar_t *path) {
    SetLastError(0);
    DWORD a = GetFileAttributesW(path);
    DWORD e = GetLastError();
    WIN32_FILE_ATTRIBUTE_DATA d = {0};
    SetLastError(0);
    BOOL ok = GetFileAttributesExW(path, GetFileExInfoStandard, &d);
    DWORD e2 = ok ? 0 : GetLastError();
    printf("GetFileAttributesW ");
    show(path, -1);
    printf(" = %08lx err=%lu; Ex = %d err=%lu attrs=%08lx size=%lu\n", a, a == INVALID_FILE_ATTRIBUTES ? e : 0, ok, e2, d.dwFileAttributes, d.nFileSizeLow);
}

static void find(const wchar_t *pattern) {
    WIN32_FIND_DATAW f;
    printf("FindFirstFileW ");
    show(pattern, -1);
    HANDLE h = FindFirstFileW(pattern, &f);
    if (h == INVALID_HANDLE_VALUE) {
        printf(" = INVALID err=%lu\n", GetLastError());
        return;
    }
    printf("\n");
    do {
        printf("  ");
        show(f.cFileName, -1);
        printf(" alt=");
        show(f.cAlternateFileName, -1);
        printf(" attrs=%08lx size=%lu\n", f.dwFileAttributes, f.nFileSizeLow);
    } while (FindNextFileW(h, &f));
    printf("  end err=%lu\n", GetLastError());
    FindClose(h);
}

static void read_back(const wchar_t *path) {
    HANDLE h = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    printf("CreateFileW read ");
    show(path, -1);
    if (h == INVALID_HANDLE_VALUE) {
        printf(" = INVALID err=%lu\n", GetLastError());
        return;
    }
    char data[512];
    DWORD got = 0;
    BOOL ok = ReadFile(h, data, sizeof data, &got, NULL);
    printf(" ok; ReadFile=%d got=%lu data=", ok, got);
    showa(data, got);
    DWORD high = 0;
    DWORD size = GetFileSize(h, &high);
    printf(" size=%lu type=%lu", size, GetFileType(h));
    BY_HANDLE_FILE_INFORMATION info;
    if (GetFileInformationByHandle(h, &info))
        printf(" info: attrs=%08lx links=%lu serial=%08lx index=%08lx%08lx", info.dwFileAttributes, info.nNumberOfLinks, info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow);
    else
        printf(" info err=%lu", GetLastError());
    wchar_t final[MAX_PATH];
    DWORD n = GetFinalPathNameByHandleW(h, final, MAX_PATH, 0);
    printf(" final=");
    if (n) show(final, -1); else printf("err %lu", GetLastError());
    printf("\n");
    CloseHandle(h);
}

static void writes(const wchar_t *base) {
    wchar_t p[MAX_PATH], q[MAX_PATH];
    swprintf(p, MAX_PATH, L"%s\\new.txt", base);
    swprintf(q, MAX_PATH, L"%s\\renamed.txt", base);
    HANDLE h = CreateFileW(p, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    printf("CreateFileW CREATE_NEW new.txt = %s err=%lu\n", h == INVALID_HANDLE_VALUE ? "INVALID" : "ok", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
    if (h != INVALID_HANDLE_VALUE) {
        DWORD put = 0;
        BOOL ok = WriteFile(h, "written\r\n", 9, &put, NULL);
        printf("WriteFile = %d put=%lu\n", ok, put);
        CloseHandle(h);
    }
    read_back(p);
    h = CreateFileW(p, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    printf("CreateFileW CREATE_NEW new.txt again = %s err=%lu\n", h == INVALID_HANDLE_VALUE ? "INVALID" : "ok", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
    h = CreateFileW(p, GENERIC_WRITE, 0, NULL, OPEN_ALWAYS, 0, NULL);
    printf("CreateFileW OPEN_ALWAYS existing = %s err=%lu\n", h == INVALID_HANDLE_VALUE ? "INVALID" : "ok", GetLastError());
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
    BOOL ok = MoveFileW(p, q);
    printf("MoveFileW new.txt renamed.txt = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    ok = MoveFileW(p, q);
    printf("MoveFileW again = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    ok = DeleteFileW(q);
    printf("DeleteFileW renamed.txt = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    ok = DeleteFileW(q);
    printf("DeleteFileW again = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    swprintf(p, MAX_PATH, L"%s\\newdir", base);
    ok = CreateDirectoryW(p, NULL);
    printf("CreateDirectoryW newdir = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    ok = CreateDirectoryW(p, NULL);
    printf("CreateDirectoryW again = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    ok = RemoveDirectoryW(p);
    printf("RemoveDirectoryW = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    ok = RemoveDirectoryW(p);
    printf("RemoveDirectoryW again = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    swprintf(p, MAX_PATH, L"%s\\sub", base);
    ok = RemoveDirectoryW(p);
    printf("RemoveDirectoryW sub (not empty) = %d err=%lu\n", ok, ok ? 0 : GetLastError());
    swprintf(p, MAX_PATH, L"%s\\hello.txt", base);
    ok = SetFileAttributesW(p, FILE_ATTRIBUTE_READONLY);
    printf("SetFileAttributesW READONLY = %d err=%lu attrs now %08lx\n", ok, ok ? 0 : GetLastError(), GetFileAttributesW(p));
    h = CreateFileW(p, GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf("CreateFileW write on read-only = %s err=%lu\n", h == INVALID_HANDLE_VALUE ? "INVALID" : "ok", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
    ok = SetFileAttributesW(p, FILE_ATTRIBUTE_NORMAL);
    printf("SetFileAttributesW NORMAL = %d err=%lu attrs now %08lx\n", ok, ok ? 0 : GetLastError(), GetFileAttributesW(p));
    swprintf(p, MAX_PATH, L"%s\\nosuchdir\\x.txt", base);
    h = CreateFileW(p, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    printf("CreateFileW CREATE_ALWAYS nosuchdir\\x.txt = %s err=%lu\n", h == INVALID_HANDLE_VALUE ? "INVALID" : "ok", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
}

int wmain(void) {
    password = _wgetenv(L"SMB479_PW");
    if (!password) {
        printf("SMB479_PW not set\n");
        return 1;
    }
    // GetVersionEx says 6.2 to a program without a manifest.
    OSVERSIONINFOW v = {sizeof v};
    LONG (WINAPI *rtl_get_version)(OSVERSIONINFOW *) = (void *)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "RtlGetVersion");
    rtl_get_version(&v);
    printf("version %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);

    printf("== drive types before mapping\n");
    drive_type(SHARE L"\\");
    drive_type(SHARE);
    drive_type(L"\\\\localhost\\nosuch\\");
    drive_type(L"\\\\localhost\\");
    drive_type(L"Z:\\");
    drive_type(L"Z:");
    drive_type(L"Q:\\");
    drive_type(L"C:\\");
    printf("GetLogicalDrives Z bit before = %lu\n", (GetLogicalDrives() >> 25) & 1);
    get_connection(L"Z:", 300);

    printf("== WNetAddConnection2W\n");
    // Before any connection of smb479u's to the server: a wrong
    // password, an unknown user, then the right one.
    add(RESOURCETYPE_DISK, L"Z:", SHARE, L"wrong-password", L"smb479u", 0);
    last_error();
    add(RESOURCETYPE_DISK, L"Z:", SHARE, L"wrong-password", L"nosuchuser479", 0);
    add(RESOURCETYPE_DISK, L"Z:", L"\\\\localhost\\nosuch", password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"Z:", SHARE, password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"Z:", SHARE, password, L"smb479u", 0);
    last_error();
    add(RESOURCETYPE_DISK, L"X:", L"\\\\localhost\\nosuch", password, L"smb479u", 0);
    last_error();
    add(RESOURCETYPE_DISK, L"X:", SHARE, L"wrong-password", L"smb479u", 0);
    last_error();
    add(RESOURCETYPE_DISK, L"X:", SHARE, L"wrong-password", L"nosuchuser479", 0);
    add(RESOURCETYPE_DISK, L"1:", SHARE, password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"X", SHARE, password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"X:\\", SHARE, password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"X:", L"localhost\\smb479", password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"X:", L"\\\\localhost", password, L"smb479u", 0);
    if (add(RESOURCETYPE_ANY, L"x:", SHARE L"\\", password, L"smb479u", 0) == 0) {
        get_connection(L"X:", 300);
        cancel(L"x:", 0, FALSE);
    }
    if (add(RESOURCETYPE_DISK, L"W:", SHARE L"\\sub", password, L"smb479u", 0) == 0) {
        get_connection(L"W:", 300);
        drive_type(L"W:\\");
        find(L"W:\\*");
        cancel(L"W:", 0, FALSE);
    }
    // The same server with other credentials while Z: is connected.
    add(RESOURCETYPE_DISK, L"V:", SHARE, NULL, NULL, 0);
    get_connection(L"V:", 300);
    cancel(L"V:", 0, TRUE);
    // Deviceless.
    add(RESOURCETYPE_DISK, NULL, SHARE, password, L"smb479u", 0);
    add(RESOURCETYPE_DISK, L"", SHARE, password, L"smb479u", 0);

    printf("== after mapping\n");
    drive_type(L"Z:\\");
    drive_type(L"z:\\");
    drive_type(L"Z:");
    printf("GetLogicalDrives Z bit after = %lu\n", (GetLogicalDrives() >> 25) & 1);
    {
        wchar_t list[512];
        DWORD n = GetLogicalDriveStringsW(512, list);
        printf("GetLogicalDriveStringsW = %lu:", n);
        for (wchar_t *p = list; *p; p += wcslen(p) + 1) {
            printf(" ");
            show(p, -1);
        }
        printf("\n");
    }

    printf("== WNetGetConnection\n");
    get_connection(L"Z:", 300);
    get_connection(L"z:", 300);
    get_connection(L"Z", 300);
    get_connection(L"Z:\\", 300);
    get_connection(L"C:", 300);
    get_connection(L"Q:", 300);
    get_connection(L"1:", 300);
    get_connection(L"", 300);
    get_connection(L"Z:", 5);
    get_connection(L"Z:", 19);
    get_connection(L"Z:", 20);
    get_connection(L"Z:", 0);
    get_connection_a("Z:", 300);
    get_connection_a("Z:", 5);
    get_connection_a("Q:", 300);
    get_connection_a("C:", 300);

    printf("== volumes\n");
    volume(L"Z:\\");
    volume(SHARE L"\\");
    volume(SHARE);
    volume(L"\\\\localhost\\nosuch\\");
    volume(L"C:\\");

    printf("== attributes\n");
    attributes(SHARE L"\\");
    attributes(SHARE);
    attributes(SHARE L"\\hello.txt");
    attributes(SHARE L"\\HELLO.TXT");
    attributes(SHARE L"\\sub");
    attributes(SHARE L"\\sub\\");
    attributes(SHARE L"\\big.bin");
    attributes(SHARE L"\\missing.txt");
    attributes(SHARE L"\\missingdir\\x.txt");
    attributes(L"\\\\localhost");
    attributes(L"\\\\localhost\\");
    attributes(L"\\\\localhost\\nosuch");
    attributes(L"\\\\localhost\\nosuch\\x.txt");
    attributes(L"\\\\localhost\\IPC$");
    attributes(L"Z:\\hello.txt");
    attributes(L"Z:\\");
    attributes(L"Z:");
    attributes(L"//localhost/smb479/hello.txt");

    printf("== find\n");
    find(SHARE L"\\*");
    find(L"Z:\\*");
    find(L"Z:\\sub\\*");
    find(L"Z:\\*.txt");
    find(L"\\\\localhost\\*");
    find(SHARE);
    find(SHARE L"\\");
    find(SHARE L"\\hello.txt");
    find(SHARE L"\\nosuch*");
    find(SHARE L"\\nosuchdir\\*");
    find(L"\\\\localhost\\nosuch\\*");

    printf("== files\n");
    read_back(SHARE L"\\hello.txt");
    read_back(L"Z:\\hello.txt");
    read_back(SHARE L"\\sub\\inner.txt");
    read_back(SHARE L"\\missing.txt");
    read_back(L"\\\\localhost\\nosuch\\x.txt");
    printf("-- writes over UNC\n");
    writes(SHARE);
    printf("-- writes on Z:\n");
    writes(L"Z:");

    printf("== current directory\n");
    {
        BOOL ok = SetCurrentDirectoryW(SHARE L"\\sub");
        wchar_t cur[MAX_PATH], full[MAX_PATH];
        GetCurrentDirectoryW(MAX_PATH, cur);
        printf("SetCurrentDirectoryW sub = %d err=%lu cur=", ok, ok ? 0 : GetLastError());
        show(cur, -1);
        GetFullPathNameW(L"..\\hello.txt", MAX_PATH, full, NULL);
        printf(" full(..\\hello.txt)=");
        show(full, -1);
        GetFullPathNameW(L"\\x.txt", MAX_PATH, full, NULL);
        printf(" full(\\x.txt)=");
        show(full, -1);
        GetFullPathNameW(L"..\\..\\..\\x.txt", MAX_PATH, full, NULL);
        printf(" full(..\\..\\..\\x.txt)=");
        show(full, -1);
        printf("\n");
        attributes(L"inner.txt");
        ok = SetCurrentDirectoryW(SHARE);
        GetCurrentDirectoryW(MAX_PATH, cur);
        printf("SetCurrentDirectoryW share (no slash) = %d cur=", ok);
        show(cur, -1);
        printf("\n");
        ok = SetCurrentDirectoryW(L"\\\\localhost\\nosuch");
        printf("SetCurrentDirectoryW nosuch = %d err=%lu\n", ok, ok ? 0 : GetLastError());
        ok = SetCurrentDirectoryW(L"Z:\\sub");
        GetCurrentDirectoryW(MAX_PATH, cur);
        printf("SetCurrentDirectoryW Z:\\sub = %d cur=", ok);
        show(cur, -1);
        printf("\n");
        SetCurrentDirectoryW(L"C:\\");
    }

    printf("== cancel\n");
    {
        HANDLE h = CreateFileW(L"Z:\\hello.txt", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        printf("open Z:\\hello.txt = %s\n", h == INVALID_HANDLE_VALUE ? "INVALID" : "ok");
        cancel(L"Z:", 0, FALSE);
        last_error();
        get_connection(L"Z:", 300);
        cancel(L"Z:", 0, TRUE);
        if (h != INVALID_HANDLE_VALUE) {
            char data[64];
            DWORD got = 0;
            BOOL ok = ReadFile(h, data, sizeof data, &got, NULL);
            printf("ReadFile on handle after forced cancel = %d err=%lu got=%lu\n", ok, ok ? 0 : GetLastError(), got);
            CloseHandle(h);
        }
    }
    cancel(L"Z:", 0, FALSE);
    last_error();
    get_connection(L"Z:", 300);
    drive_type(L"Z:\\");
    printf("GetLogicalDrives Z bit after cancel = %lu\n", (GetLogicalDrives() >> 25) & 1);
    cancel(SHARE, 0, FALSE);
    cancel(SHARE, 0, FALSE);
    cancel(L"1:", 0, FALSE);
    cancel(L"Q:", 0, FALSE);
    cancel(L"\\\\localhost\\nosuch", 0, FALSE);
    if (add(RESOURCETYPE_DISK, L"z:", SHARE, password, L"smb479u", 0) == 0) {
        get_connection(L"Z:", 300);
        cancel(L"z:", 0, FALSE);
    }
    attributes(L"Z:\\hello.txt");
    find(L"Z:\\*");

    printf("== nonexistent server (last: it may take long)\n");
    drive_type(L"\\\\smb479-nosuchhost\\x\\");
    attributes(L"\\\\smb479-nosuchhost\\x\\y.txt");
    add(RESOURCETYPE_DISK, L"X:", L"\\\\smb479-nosuchhost\\x", password, L"smb479u", 0);
    last_error();
    printf("done\n");
    return 0;
}
