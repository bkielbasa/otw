/* A helper of pipe1621.cmd round 5 (#1661): starts %ComSpec% with exactly
 * the command line after the first '#' of its own, so cmd.exe can be given
 * a program word no cmd would write (x/c, cmd.exe/c, "x/c"), waits for it
 * and prints its exit code. `run1661 env` prints the variables of its
 * environment whose name starts with '=' (what cmd hands a program).
 *
 * Built 64-bit: cl /nologo /W3 run1661.c
 * Run from a batch file: run1661.exe #x/c echo hi
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

int wmain(void)
{
    wchar_t *line = GetCommandLineW();
    wchar_t *hash = wcschr(line, L'#');
    if (!hash) {
        wchar_t *block = GetEnvironmentStringsW();
        for (wchar_t *at = block; *at; at += wcslen(at) + 1) {
            if (at[0] == L'=')
                wprintf(L"env [%ls]\n", at);
        }
        FreeEnvironmentStringsW(block);
        return 0;
    }
    wchar_t app[MAX_PATH];
    if (!GetEnvironmentVariableW(L"ComSpec", app, MAX_PATH))
        return 2;
    wchar_t *copy = _wcsdup(hash + 1);
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (!CreateProcessW(app, copy, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        wprintf(L"CreateProcess failed %lu\n", GetLastError());
        return 3;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    wprintf(L"exit=%lu\n", code);
    fflush(stdout);
    return 0;
}
