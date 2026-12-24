/* Small APIs programs stub on OTW (#1852): the LSA policy calls 7-Zip's
 * file manager makes for the large-pages right (LsaOpenPolicy,
 * LsaAddAccountRights, LsaEnumerateAccountRights, LsaRemoveAccountRights,
 * LsaClose, LsaFreeMemory, LsaNtStatusToWinError) as the runner's
 * elevated account and as a token with Administrators deny-only;
 * SetFileApisToOEM / SetFileApisToANSI / AreFileApisANSI and what the A
 * file functions do with a byte over 0x7f then; PathIsRootA/W; OpenIcon.
 *
 * Each line: a case, then what the call gave (status=0x... of an NTSTATUS,
 * ret= gle= of a BOOL, units= of a name in UTF-16, bytes= of one in a
 * code page).
 *
 * cl /nologo /W3 /MT api1852.c
 * `api1852 lsachild` is the child the restricted token runs.
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ntsecapi.h>
#include <shlwapi.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "shlwapi.lib")
#pragma comment(lib, "user32.lib")

static void lsa_string(LSA_UNICODE_STRING *s, const wchar_t *text)
{
    s->Buffer = (wchar_t *)text;
    s->Length = (USHORT)(wcslen(text) * 2);
    s->MaximumLength = s->Length + 2;
}

static PSID own_sid(void)
{
    static BYTE buffer[256];
    HANDLE token;
    DWORD n;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    GetTokenInformation(token, TokenUser, buffer, sizeof buffer, &n);
    CloseHandle(token);
    return ((TOKEN_USER *)buffer)->User.Sid;
}

static void opens(const char *who)
{
    static const struct { const char *name; ACCESS_MASK access; } cases[] = {
        { "create-lookup", POLICY_CREATE_ACCOUNT | POLICY_LOOKUP_NAMES },
        { "lookup", POLICY_LOOKUP_NAMES },
        { "view-local", POLICY_VIEW_LOCAL_INFORMATION },
        { "zero", 0 },
        { "all", POLICY_ALL_ACCESS },
        { "maximum", MAXIMUM_ALLOWED },
    };
    LSA_OBJECT_ATTRIBUTES oa;
    LSA_HANDLE h;
    NTSTATUS status;
    int i;
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        ZeroMemory(&oa, sizeof oa);
        h = (LSA_HANDLE)(ULONG_PTR)0xcdcdcdcd;
        status = LsaOpenPolicy(NULL, &oa, cases[i].access, &h);
        printf("%s-open-%s status=0x%08lx handle=%s\n", who, cases[i].name, (unsigned long)status,
               h == (LSA_HANDLE)(ULONG_PTR)0xcdcdcdcd ? "untouched" : h ? "set" : "null");
        if (status == 0)
            printf("%s-close-%s status=0x%08lx\n", who, cases[i].name, (unsigned long)LsaClose(h));
    }
}

static void rights(const char *label, LSA_HANDLE h, PSID sid)
{
    LSA_UNICODE_STRING *list = NULL;
    ULONG count = 0xcdcdcdcd, i;
    NTSTATUS status = LsaEnumerateAccountRights(h, sid, &list, &count);
    printf("%s status=0x%08lx count=%lu", label, (unsigned long)status, (unsigned long)count);
    if (status == 0) {
        for (i = 0; i < count; i++)
            printf(" [%.*ls]", (int)(list[i].Length / 2), list[i].Buffer);
        printf(" free=0x%08lx", (unsigned long)LsaFreeMemory(list));
    } else {
        printf(" list=%s", list ? "set" : "null");
    }
    printf("\n");
}

static void add(const char *label, LSA_HANDLE h, PSID sid, const wchar_t *right, ULONG count)
{
    LSA_UNICODE_STRING s;
    lsa_string(&s, right);
    printf("%s status=0x%08lx\n", label, (unsigned long)LsaAddAccountRights(h, sid, &s, count));
}

static void lsa(void)
{
    static const ULONG statuses[] = {
        0, 0xC0000022, 0xC0000034, 0xC0000060, 0xC0000008, 0xC000000D, 0xC0000017, 0x80000005, 0x00000103,
        0xC00000BB, 0xC0000001, 0xC0000005, 0xC0000041, 0xC000005F, 0xC0000073, 0xC00000E3, 0x12345678,
        0xC0000135, 0xC0000043, 0x80000006, 0x00000102, 0xC0000002, 0xC000000F, 0xC000003A, 0xC0000033,
    };
    LSA_OBJECT_ATTRIBUTES oa;
    LSA_HANDLE h = NULL;
    LSA_UNICODE_STRING two[2];
    NTSTATUS status;
    PSID sid = own_sid(), everyone = NULL;
    SID_IDENTIFIER_AUTHORITY world = SECURITY_WORLD_SID_AUTHORITY;
    int i;
    AllocateAndInitializeSid(&world, 1, SECURITY_WORLD_RID, 0, 0, 0, 0, 0, 0, 0, &everyone);
    for (i = 0; i < (int)(sizeof statuses / sizeof statuses[0]); i++)
        printf("lsa-winerror 0x%08lx=%lu\n", statuses[i], (unsigned long)LsaNtStatusToWinError((NTSTATUS)statuses[i]));
    opens("admin");
    ZeroMemory(&oa, sizeof oa);
    status = LsaOpenPolicy(NULL, &oa, POLICY_CREATE_ACCOUNT | POLICY_LOOKUP_NAMES, &h);
    printf("lsa-open status=0x%08lx\n", (unsigned long)status);
    rights("lsa-enum-before", h, sid);
    add("lsa-add-lockmemory", h, sid, L"SeLockMemoryPrivilege", 1);
    rights("lsa-enum-after", h, sid);
    add("lsa-add-again", h, sid, L"SeLockMemoryPrivilege", 1);
    add("lsa-add-bogus", h, sid, L"SeNoSuchPrivilege", 1);
    add("lsa-add-lower", h, sid, L"selockmemoryprivilege", 1);
    add("lsa-add-logonright", h, sid, L"SeServiceLogonRight", 1);
    add("lsa-add-zero", h, sid, L"SeLockMemoryPrivilege", 0);
    lsa_string(&two[0], L"SeBackupPrivilege");
    lsa_string(&two[1], L"SeNoSuchPrivilege");
    printf("lsa-add-two-one-bogus status=0x%08lx\n", (unsigned long)LsaAddAccountRights(h, sid, two, 2));
    rights("lsa-enum-three", h, sid);
    add("lsa-add-null-handle", NULL, sid, L"SeLockMemoryPrivilege", 1);
    add("lsa-add-everyone", h, everyone, L"SeLockMemoryPrivilege", 1);
    rights("lsa-enum-everyone", h, everyone);
    lsa_string(&two[0], L"SeLockMemoryPrivilege");
    printf("lsa-remove-one status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, everyone, FALSE, two, 1));
    rights("lsa-enum-everyone-after", h, everyone);
    lsa_string(&two[0], L"SeServiceLogonRight");
    printf("lsa-remove-notheld status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, sid, FALSE, two, 1));
    lsa_string(&two[0], L"SeLockMemoryPrivilege");
    printf("lsa-remove-mine status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, sid, FALSE, two, 1));
    lsa_string(&two[0], L"SeBackupPrivilege");
    printf("lsa-remove-backup status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, sid, FALSE, two, 1));
    rights("lsa-enum-end", h, sid);
    printf("lsa-remove-all status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, sid, TRUE, NULL, 0));
    rights("lsa-enum-all-removed", h, sid);
    /* Round 2: a right not held by an account that has others; all
     * removed of one that has some; the calls with no policy handle. (A
     * second LsaClose of a handle frees its memory twice: round 1 ended
     * there, 0xc0000374.) */
    add("lsa-r2-add-lockmemory", h, sid, L"SeLockMemoryPrivilege", 1);
    lsa_string(&two[0], L"SeBackupPrivilege");
    printf("lsa-r2-remove-notheld status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, sid, FALSE, two, 1));
    rights("lsa-r2-enum-kept", h, sid);
    add("lsa-r2-add-logonright", h, sid, L"SeBatchLogonRight", 1);
    printf("lsa-r2-remove-all status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(h, sid, TRUE, NULL, 0));
    rights("lsa-r2-enum-gone", h, sid);
    rights("lsa-r2-enum-null-handle", NULL, sid);
    lsa_string(&two[0], L"SeLockMemoryPrivilege");
    printf("lsa-r2-remove-null-handle status=0x%08lx\n", (unsigned long)LsaRemoveAccountRights(NULL, sid, FALSE, two, 1));
    printf("lsa-close status=0x%08lx\n", (unsigned long)LsaClose(h));
    printf("lsa-close-null status=0x%08lx\n", (unsigned long)LsaClose(NULL));
    printf("lsa-free-null status=0x%08lx\n", (unsigned long)LsaFreeMemory(NULL));
    FreeSid(everyone);
}

/* The same opens as a token with Administrators deny-only: a thread
 * impersonating it, and a child process started with it. */
static void restricted(void)
{
    SID_IDENTIFIER_AUTHORITY nt = SECURITY_NT_AUTHORITY;
    SID_AND_ATTRIBUTES deny;
    HANDLE token, restricted_token, imp;
    PSID admins = NULL;
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    wchar_t cmd[MAX_PATH + 32], self[MAX_PATH];
    OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &token);
    AllocateAndInitializeSid(&nt, 2, SECURITY_BUILTIN_DOMAIN_RID, DOMAIN_ALIAS_RID_ADMINS, 0, 0, 0, 0, 0, 0, &admins);
    deny.Sid = admins;
    deny.Attributes = 0;
    if (!CreateRestrictedToken(token, DISABLE_MAX_PRIVILEGE, 1, &deny, 0, NULL, 0, NULL, &restricted_token)) {
        printf("restricted-token gle=%lu\n", GetLastError());
        return;
    }
    if (DuplicateToken(restricted_token, SecurityImpersonation, &imp) && SetThreadToken(NULL, imp)) {
        opens("imp");
        RevertToSelf();
    } else {
        printf("imp-token gle=%lu\n", GetLastError());
    }
    GetModuleFileNameW(NULL, self, MAX_PATH);
    swprintf(cmd, MAX_PATH + 32, L"\"%ls\" lsachild", self);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    fflush(stdout);
    if (CreateProcessAsUserW(restricted_token, NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 30000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    } else {
        printf("child-start gle=%lu\n", GetLastError());
    }
    FreeSid(admins);
}

static void units(const char *label, const wchar_t *name)
{
    printf("%s units=", label);
    for (; *name; name++)
        printf("%04x ", *name);
    printf("\n");
}

static void bytes(const char *label, const char *name)
{
    printf("%s bytes=", label);
    for (; *name; name++)
        printf("%02x ", (unsigned char)*name);
    printf("\n");
}

static DWORD WINAPI other_thread(void *unused)
{
    (void)unused;
    printf("oem-other-thread ansi=%d\n", AreFileApisANSI());
    return 0;
}

/* The A file functions under SetFileApisToOEM: a name with 0x81 (OEM 437
 * u-umlaut; Windows-1252 has none: U+0081) made by CreateFileA, read back
 * by FindFirstFileW; a name made with U+00E9 read back by FindFirstFileA
 * (OEM 0x82, ANSI 0xe9). Other A functions for comparison. */
static void file_apis(void)
{
    char dir[MAX_PATH], path[MAX_PATH], back[MAX_PATH];
    wchar_t wdir[MAX_PATH], wpath[MAX_PATH];
    WIN32_FIND_DATAW fw;
    WIN32_FIND_DATAA fa;
    HANDLE h, t;
    DWORD n;
    printf("oem-start ansi=%d acp=%u oemcp=%u\n", AreFileApisANSI(), GetACP(), GetOEMCP());
    GetTempPathA(MAX_PATH, dir);
    strcat(dir, "oem1852");
    CreateDirectoryA(dir, NULL);
    MultiByteToWideChar(CP_ACP, 0, dir, -1, wdir, MAX_PATH);
    SetFileApisToOEM();
    printf("oem-set ansi=%d\n", AreFileApisANSI());
    t = CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    sprintf(path, "%s\\a\x81.txt", dir);
    h = CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    printf("oem-createfilea %s\n", h == INVALID_HANDLE_VALUE ? "failed" : "ok");
    CloseHandle(h);
    swprintf(wpath, MAX_PATH, L"%ls\\a*.txt", wdir);
    h = FindFirstFileW(wpath, &fw);
    if (h != INVALID_HANDLE_VALUE) {
        units("oem-created-name", fw.cFileName);
        FindClose(h);
    }
    printf("oem-getfileattributesa ok=%d\n", GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES);
    printf("oem-deletefilea ret=%d\n", DeleteFileA(path));
    swprintf(wpath, MAX_PATH, L"%ls\\b\x00e9.txt", wdir);
    h = CreateFileW(wpath, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(h);
    sprintf(path, "%s\\b*.txt", dir);
    h = FindFirstFileA(path, &fa);
    if (h != INVALID_HANDLE_VALUE) {
        bytes("oem-findfirsta-name", fa.cFileName);
        FindClose(h);
    }
    sprintf(path, "%s\\b\x82.txt", dir);
    n = GetFullPathNameA(path, MAX_PATH, back, NULL);
    printf("oem-getfullpathnamea n=%lu same=%d\n", n, strcmp(path, back) == 0);
    printf("oem-open-by-oem-byte ok=%d\n", GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES);
    SetEnvironmentVariableW(L"X1852", L"\x00e9");
    GetEnvironmentVariableA("X1852", back, MAX_PATH);
    bytes("oem-getenvironmentvariablea", back);
    /* (Round 2: more paths given back, from a folder named with U+00E9.) */
    swprintf(wpath, MAX_PATH, L"%ls\\d\x00e9", wdir);
    CreateDirectoryW(wpath, NULL);
    SetCurrentDirectoryW(wpath);
    n = GetCurrentDirectoryA(MAX_PATH, back);
    bytes("oem-r2-getcurrentdirectorya-last", back + n - 2);
    n = GetFullPathNameA("x", MAX_PATH, back, NULL);
    bytes("oem-r2-getfullpathnamea-relative-last", back + n - 4);
    sprintf(path, "%s\\d\x82", dir);
    printf("oem-r2-setcurrentdirectorya-oem ret=%d\n", SetCurrentDirectoryA(path));
    sprintf(path, "%s\\d\xe9", dir);
    printf("oem-r2-setcurrentdirectorya-ansi ret=%d\n", SetCurrentDirectoryA(path));
    SetCurrentDirectoryA(dir);
    RemoveDirectoryW(wpath);
    swprintf(wpath, MAX_PATH, L"%ls\\b\x00e9.txt", wdir);
    SetFileApisToANSI();
    printf("ansi-set ansi=%d\n", AreFileApisANSI());
    printf("ansi-open-by-oem-byte ok=%d\n", GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES);
    sprintf(path, "%s\\b*.txt", dir);
    h = FindFirstFileA(path, &fa);
    if (h != INVALID_HANDLE_VALUE) {
        bytes("ansi-findfirsta-name", fa.cFileName);
        FindClose(h);
    }
    DeleteFileW(wpath);
    RemoveDirectoryW(wdir);
}

static void root(const char *a)
{
    wchar_t w[64];
    MultiByteToWideChar(CP_ACP, 0, a, -1, w, 64);
    printf("root [%s] a=%d w=%d\n", a, PathIsRootA(a) ? 1 : 0, PathIsRootW(w) ? 1 : 0);
}

static void roots(void)
{
    static const char *const cases[] = {
        "\\", "C:\\", "c:\\", "C:", "C:\\a", "C:/", "/", "//", "\\\\", "\\\\server", "\\\\server\\",
        "\\\\server\\share", "\\\\server\\share\\", "\\\\server\\share\\a", "\\\\?\\C:\\", "\\\\?\\",
        "\\\\.\\", "\\a", "a", "", "1:\\", "C:\\\\", "\\\\server\\\\", "\\\\\\", "\\\\server/share",
        "//server/share", " C:\\", "C:\\ ", "\\\\?\\UNC\\server\\share", "\\\\a\\b\\c",
    };
    int i;
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++)
        root(cases[i]);
    printf("root null a=%d w=%d\n", PathIsRootA(NULL) ? 1 : 0, PathIsRootW(NULL) ? 1 : 0);
}

static void state(const char *label, HWND w)
{
    printf("%s iconic=%d zoomed=%d visible=%d foreground=%d active=%d\n", label, IsIconic(w) ? 1 : 0, IsZoomed(w) ? 1 : 0,
           IsWindowVisible(w) ? 1 : 0, GetForegroundWindow() == w, GetActiveWindow() == w);
}

static void icon(void)
{
    HWND w, other;
    BOOL ret;
    WNDCLASSA wc;
    MSG msg;
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "icon1852";
    RegisterClassA(&wc);
    w = CreateWindowA("icon1852", "w", WS_OVERLAPPEDWINDOW, 10, 10, 200, 100, NULL, NULL, wc.hInstance, NULL);
    other = CreateWindowA("icon1852", "o", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 300, 10, 200, 100, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(other);
    ShowWindow(w, SW_SHOWMINNOACTIVE);
    state("icon-minimized", w);
    SetLastError(0xdead);
    ret = OpenIcon(w);
    printf("icon-open ret=%d gle=%lu\n", ret ? 1 : 0, GetLastError());
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageA(&msg);
    state("icon-after", w);
    SetLastError(0xdead);
    ret = OpenIcon(w);
    printf("icon-open-normal ret=%d gle=%lu\n", ret ? 1 : 0, GetLastError());
    state("icon-normal-after", w);
    ShowWindow(w, SW_SHOWMAXIMIZED);
    ShowWindow(w, SW_SHOWMINNOACTIVE);
    state("icon-max-minimized", w);
    ret = OpenIcon(w);
    printf("icon-open-max ret=%d\n", ret ? 1 : 0);
    state("icon-max-after", w);
    ShowWindow(w, SW_HIDE);
    SetForegroundWindow(other);
    ret = OpenIcon(w);
    printf("icon-open-hidden ret=%d\n", ret ? 1 : 0);
    state("icon-hidden-after", w);
    SetLastError(0xdead);
    ret = OpenIcon((HWND)(ULONG_PTR)0x1234);
    printf("icon-open-bad ret=%d gle=%lu\n", ret ? 1 : 0, GetLastError());
    SetLastError(0xdead);
    ret = OpenIcon(NULL);
    printf("icon-open-null ret=%d gle=%lu\n", ret ? 1 : 0, GetLastError());
    DestroyWindow(w);
    DestroyWindow(other);
}

/* Round 2: SetFileApisToOEM as a process's first call, before any A file
 * function (round 1 called GetTempPathA and CreateDirectoryA first, and
 * Server 2022 then made the A names in ANSI all the same). */
static void oem_first(void)
{
    wchar_t wdir[MAX_PATH], wpath[MAX_PATH];
    char path[MAX_PATH];
    WIN32_FIND_DATAW fw;
    HANDLE h;
    SetFileApisToOEM();
    GetTempPathW(MAX_PATH, wdir);
    WideCharToMultiByte(CP_OEMCP, 0, wdir, -1, path, MAX_PATH, NULL, NULL);
    strcat(path, "f\x81.txt");
    h = CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    printf("first-createfilea %s\n", h == INVALID_HANDLE_VALUE ? "failed" : "ok");
    swprintf(wpath, MAX_PATH, L"%lsf*.txt", wdir);
    {
        HANDLE f = FindFirstFileW(wpath, &fw);
        if (f != INVALID_HANDLE_VALUE) {
            units("first-created-name", fw.cFileName);
            FindClose(f);
        }
    }
    CloseHandle(h);
}

static void oem_child(void)
{
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    char cmd[MAX_PATH + 32], self[MAX_PATH];
    GetModuleFileNameA(NULL, self, MAX_PATH);
    sprintf(cmd, "\"%s\" oemfirst", self);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    if (CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 30000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "lsachild")) {
        opens("child");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "oemfirst")) {
        oem_first();
        return 0;
    }
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    roots();
    file_apis();
    icon();
    lsa();
    restricted();
    oem_child();
    printf("end\n");
    return 0;
}
