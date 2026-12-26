/* cmdline2210.c: the command line a child reads when CreateProcess was
 * given no application name (#2210). The MSYS2 runtime starts its console
 * helper as `C:\Program Files\Git\usr\bin\cygwin-console-helper.exe 0x1 0x2`
 * with no quotes, and the helper takes its arguments from argv.
 *
 * The program copies itself to C:\otw 2210\a b\, once as plain.exe and
 * once as `sp ace.exe`, and to C:\otw2210\ (no space), starts each and has
 * the child write its command line, argc and argv to stdout.
 *
 * cl /nologo /W3 cmdline2210.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static void start(const char *label, const wchar_t *app, const wchar_t *line)
{
    wchar_t buffer[1024];
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    wcscpy(buffer, line);
    printf("%s app=[%ls] line=[%ls]\n", label, app ? app : L"NULL", line);
    SetEnvironmentVariableW(L"OTW2210", L"child");
    SetLastError(0);
    if (!CreateProcessW(app, buffer, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("  failed %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 20000);
    printf("  buffer after=[%ls]\n", buffer);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

static void start_a(const char *label, const char *line)
{
    char buffer[1024];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    strcpy(buffer, line);
    printf("%s app=[NULL] line=[%s]\n", label, line);
    if (!CreateProcessA(NULL, buffer, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("  failed %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 20000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

int main(int argc, char **argv)
{
    int i;
    wchar_t self[MAX_PATH];
    setvbuf(stdout, NULL, _IONBF, 0);
    if (GetEnvironmentVariableW(L"OTW2210", NULL, 0)) {
        printf("  child [%ls] argc=%d", GetCommandLineW(), argc);
        for (i = 0; i < argc; i++)
            printf(" [%s]", argv[i]);
        printf("\n");
        return 0;
    }
    GetModuleFileNameW(NULL, self, MAX_PATH);
    CreateDirectoryW(L"C:\\otw 2210", NULL);
    CreateDirectoryW(L"C:\\otw 2210\\a b", NULL);
    CreateDirectoryW(L"C:\\otw2210", NULL);
    CopyFileW(self, L"C:\\otw 2210\\a b\\plain.exe", FALSE);
    CopyFileW(self, L"C:\\otw 2210\\a b\\sp ace.exe", FALSE);
    CopyFileW(self, L"C:\\otw2210\\plain.exe", FALSE);
    start("spaces", NULL, L"C:\\otw 2210\\a b\\plain.exe 0x904 0x908");
    start("spaces-noext", NULL, L"C:\\otw 2210\\a b\\plain 0x904 0x908");
    start("spaces-noargs", NULL, L"C:\\otw 2210\\a b\\plain.exe");
    start("spaces-two", NULL, L"C:\\otw 2210\\a b\\plain.exe  0x904   0x908 ");
    start("spaces-tab", NULL, L"C:\\otw 2210\\a b\\plain.exe\t0x904 0x908");
    start("spaces-name", NULL, L"C:\\otw 2210\\a b\\sp ace.exe 0x904 0x908");
    start("spaces-quoted-arg", NULL, L"C:\\otw 2210\\a b\\plain.exe \"x y\" z");
    start("quoted", NULL, L"\"C:\\otw 2210\\a b\\plain.exe\" 0x904 0x908");
    start("app", L"C:\\otw 2210\\a b\\plain.exe", L"C:\\otw 2210\\a b\\plain.exe 0x904 0x908");
    start("nospace", NULL, L"C:\\otw2210\\plain.exe 0x904 0x908");
    start("nospace-noext", NULL, L"C:\\otw2210\\plain 0x904 0x908");
    start("missing", NULL, L"C:\\otw 2210\\a b\\none.exe 0x904 0x908");
    SetCurrentDirectoryW(L"C:\\otw 2210\\a b");
    start("current", NULL, L"plain.exe 0x904 0x908");
    start("current-name", NULL, L"sp ace.exe 0x904 0x908");
    start_a("ansi-spaces", "C:\\otw 2210\\a b\\plain.exe 0x904 0x908");
    printf("done\n");
    return 0;
}
