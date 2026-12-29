/* label2694.c: SetVolumeLabelA and SetVolumeLabelW (#2694), on volumes of
 * virtual disks made for the run, elevated and with a token without its
 * administrators' group.
 *
 *   label2694 X FS     drive X:, a volume of file system FS the run may
 *                      change (`fs-` lines); with FS ntfs the roots too
 *   label2694 X limited
 *
 * Each line: a case, the call's result and error (0xdead: none set), then
 * the label GetVolumeInformationW gives.
 *
 * cl /nologo /W3 /MT label2694.c advapi32.lib
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "advapi32.lib")

static WCHAR root[8] = L"X:\\";
static char fs[16];

static void label_now(void)
{
    WCHAR label[64] = L"?";
    int i;
    if (!GetVolumeInformationW(root, label, 64, NULL, NULL, NULL, NULL, 0)) {
        printf(" label error %lu\n", GetLastError());
        return;
    }
    printf(" label \"");
    for (i = 0; label[i]; i++)
        printf(label[i] >= 32 && label[i] < 127 ? "%c" : "{%x}", label[i]);
    printf("\"\n");
    fflush(stdout);
}

static void set(const char *name, const WCHAR *at, const WCHAR *label)
{
    BOOL ret;
    DWORD error;
    SetLastError(0xdead);
    ret = SetVolumeLabelW(at, label);
    error = GetLastError();
    printf("%s-%s ret=%d gle=%lu", fs, name, ret, error);
    label_now();
}

static void set_a(const char *name, const char *at, const char *label)
{
    BOOL ret;
    DWORD error;
    SetLastError(0xdead);
    ret = SetVolumeLabelA(at, label);
    error = GetLastError();
    printf("%s-%s ret=%d gle=%lu", fs, name, ret, error);
    label_now();
}

static void labels(void)
{
    static const WCHAR odd[] = L"*?/\\|.,;:+=[]<>\"&^()@";
    WCHAR one[4] = L"a.b";
    int i;
    char name[32];
    set("start", root, L"FIRST");
    set("mixed", root, L"Mixed Case");
    set("eleven", root, L"ABCDEFGHIJK");
    set("twelve", root, L"ABCDEFGHIJKL");
    set("fifteen", root, L"ABCDEFGHIJKLMNO");
    set("sixteen", root, L"ABCDEFGHIJKLMNOP");
    set("thirtytwo", root, L"ABCDEFGHIJKLMNOPQRSTUVWXYZ123456");
    set("thirtythree", root, L"ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567");
    set("fortyfive", root, L"ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890123456789");
    set("empty", root, L"");
    set("back", root, L"BACK");
    set("null", root, NULL);
    set("spaces", root, L" a b ");
    set("only-space", root, L" ");
    set("umlaut", root, L"\x00e4\x00d6x");
    set("cyrillic", root, L"\x0416\x0436");
    set("chinese", root, L"\x4e2d\x6587");
    set("control", root, L"a\x0001z");
    set("before-odd", root, L"ODD");
    for (i = 0; odd[i]; i++) {
        one[1] = odd[i];
        sprintf(name, "odd-%02x", odd[i]);
        set(name, root, one);
    }
    sprintf(name, "%c:\\", (char)root[0]);
    set_a("ansi", name, "Ansi");
    set_a("ansi-null", name, NULL);
    set_a("ansi-umlaut", name, "\xe4x");
}

static void roots(void)
{
    WCHAR guid[80] = L"", path[80], folder[20];
    char narrow[8] = "X:\\";
    set("roots", root, L"ROOTS");
    wcscpy(path, root);
    path[2] = 0;
    set("no-backslash", path, L"R1");
    wcscpy(path, root);
    path[2] = '/';
    set("slash", path, L"R2");
    path[0] |= 0x20;
    path[2] = '\\';
    set("lower-case", path, L"R3");
    wcscpy(folder, root);
    wcscat(folder, L"folder");
    CreateDirectoryW(folder, NULL);
    set("folder", folder, L"R4");
    wcscat(folder, L"\\");
    set("folder-backslash", folder, L"R5");
    set("missing-drive", L"Q:\\", L"R6");
    set("missing-drive-too-long", L"Q:\\", L"ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567");
    set("empty-root", L"", L"R7");
    set("nonsense", L"nonsense", L"R8");
    set("nonsense-backslash", L"nonsense\\", L"R9");
    wcscpy(path, L"\\\\?\\");
    wcscat(path, root);
    set("long-prefix", path, L"R10");
    wcscpy(path, L"\\\\.\\");
    wcscat(path, root);
    set("device-prefix", path, L"R11");
    GetVolumeNameForVolumeMountPointW(root, guid, 80);
    set("volume-name", guid, L"R12");
    guid[wcslen(guid) - 1] = 0;
    set("volume-name-bare", guid, L"R13");
    set("share", L"\\\\localhost\\C$\\", L"R14");
    set("no-share", L"\\\\localhost\\none2694\\", L"R15");
    SetCurrentDirectoryW(root);
    set("null-root", NULL, L"R16");
    SetCurrentDirectoryW(folder);
    set("null-root-in-folder", NULL, L"R17");
    set("dot", L".\\", L"R18");
    set("backslash", L"\\", L"R19");
    SetCurrentDirectoryW(L"C:\\");
    DefineDosDeviceW(0, L"W:", folder);
    set("defined-drive", L"W:\\", L"R20");
    DefineDosDeviceW(DDD_REMOVE_DEFINITION, L"W:", NULL);
    set_a("ansi-missing-drive", "Q:\\", "A1");
    narrow[0] = (char)root[0];
    set_a("ansi-back", narrow, "ROOTS");
}

static void limited(void)
{
    HANDLE token, less = NULL, as = NULL;
    OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &token);
    if (!CreateRestrictedToken(token, LUA_TOKEN, 0, NULL, 0, NULL, 0, NULL, &less)
        || !DuplicateTokenEx(less, TOKEN_ALL_ACCESS, NULL, SecurityImpersonation, TokenImpersonation, &as)
        || !SetThreadToken(NULL, as)) {
        printf("no limited token: error %lu\n", GetLastError());
        return;
    }
    set("set", root, L"NOT");
    set("same", root, L"ROOTS");
    set("clear", root, NULL);
    set("too-long", root, L"ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567");
    set("missing-drive", L"Q:\\", L"NOT");
    set("system-drive", L"C:\\", L"NOT");
    RevertToSelf();
}

int main(int argc, char **argv)
{
    if (argc < 3)
        return 2;
    root[0] = (WCHAR)argv[1][0];
    strcpy(fs, argv[2]);
    if (!strcmp(fs, "limited")) {
        limited();
        return 0;
    }
    labels();
    if (!strcmp(fs, "ntfs"))
        roots();
    return 0;
}
