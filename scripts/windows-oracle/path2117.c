/* The path a child process's GetModuleFileName gives when CreateProcess
 * names its program with forward slashes, `.` and `..` (#2117: OBS Studio
 * starts "C:/Program Files/obs-studio/bin/64bit/obs-qsv-test.exe"; that
 * child's libvpl cuts its path at the last backslash).
 *
 * path2117.exe          the cases, each a child of this program
 * path2117.exe child    print what the child sees
 */
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

static int child(void)
{
    wchar_t w[MAX_PATH];
    char a[MAX_PATH];
    DWORD nw = GetModuleFileNameW(NULL, w, MAX_PATH);
    DWORD na = GetModuleFileNameA(NULL, a, MAX_PATH);
    printf("  GetModuleFileNameW=%lu \"%ls\"\n", nw, w);
    printf("  GetModuleFileNameA=%lu \"%s\"\n", na, a);
    printf("  GetCommandLineW=\"%ls\"\n", GetCommandLineW());
    fflush(stdout);
    return 0;
}

static void start(const char *label, const wchar_t *application, const wchar_t *line)
{
    wchar_t buffer[2 * MAX_PATH];
    STARTUPINFOW si = {sizeof(si)};
    PROCESS_INFORMATION pi;
    wcscpy(buffer, line);
    printf("case %s: application %ls%ls%ls, line \"%ls\"\n", label, application ? L"\"" : L"", application ? application : L"NULL",
           application ? L"\"" : L"", line);
    fflush(stdout);
    if (!CreateProcessW(application, buffer, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("  CreateProcessW failed %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    {
        wchar_t image[MAX_PATH];
        DWORD size = MAX_PATH;
        if (QueryFullProcessImageNameW(pi.hProcess, 0, image, &size)) {
            printf("  QueryFullProcessImageNameW=%lu \"%ls\"\n", size, image);
        }
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

int main(int argc, char **argv)
{
    wchar_t self[MAX_PATH], dir[MAX_PATH], fwd[MAX_PATH], line[2 * MAX_PATH], app[MAX_PATH];
    wchar_t *slash;
    size_t i;
    if (argc > 1 && strcmp(argv[1], "child") == 0) {
        return child();
    }
    GetModuleFileNameW(NULL, self, MAX_PATH);
    wcscpy(dir, self);
    slash = wcsrchr(dir, L'\\');
    *slash = 0;
    /* The directory with forward slashes. */
    wcscpy(fwd, dir);
    for (i = 0; fwd[i]; i++) {
        if (fwd[i] == L'\\') {
            fwd[i] = L'/';
        }
    }
    swprintf(line, 2 * MAX_PATH, L"\"%ls\" child", self);
    start("a-backslashes", NULL, line);
    swprintf(line, 2 * MAX_PATH, L"\"%ls/path2117.exe\" child", fwd);
    start("b-forward", NULL, line);
    swprintf(line, 2 * MAX_PATH, L"\"%ls/path2117.exe\" child", dir);
    start("c-mixed", NULL, line);
    swprintf(line, 2 * MAX_PATH, L"\"%ls/./nosuch/../path2117.exe\" child", fwd);
    start("d-dots", NULL, line);
    swprintf(line, 2 * MAX_PATH, L"\"%ls//path2117.exe\" child", fwd);
    start("e-double", NULL, line);
    swprintf(line, 2 * MAX_PATH, L"\"%lc%ls/path2117.exe\" child", towlower(fwd[0]), fwd + 1);
    start("f-lower-drive", NULL, line);
    swprintf(app, MAX_PATH, L"%ls/path2117.exe", fwd);
    start("g-application", app, L"x child");
    swprintf(line, 2 * MAX_PATH, L"%ls/path2117.exe child", fwd);
    start("h-unquoted", NULL, line);
    SetCurrentDirectoryW(dir);
    start("i-relative", NULL, L"\"./path2117.exe\" child");
    return 0;
}
