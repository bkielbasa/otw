// Whether a file beside a program, named as a DLL of Windows, is taken
// for that DLL (#1130). Built three ways:
//   -DFAKE      the file beside the program: one export, otw_marker
//   -DIMPORTER  a program that imports otw_marker from NAME.dll
//   (neither)   runs the importer, then loads NAME.dll by name and by path
// `knowndll1130.exe NAME DIRECTORY`
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

#if defined(FAKE)
__declspec(dllexport) int otw_marker(void) { return 1130; }
#elif defined(IMPORTER)
__declspec(dllimport) int otw_marker(void);
int main(void) { return otw_marker() == 1130 ? 0 : 1; }
#else
static void load(const char *how, const wchar_t *what, const wchar_t *dir) {
    HMODULE module = LoadLibraryW(what);
    wchar_t path[MAX_PATH] = L"";
    if (!module) {
        printf(" %s=error%lu", how, GetLastError());
        return;
    }
    GetModuleFileNameW(module, path, MAX_PATH);
    printf(" %s=%s", how, _wcsnicmp(path, dir, wcslen(dir)) == 0 ? "local" : "system");
    FreeLibrary(module);
}

int wmain(int argc, wchar_t **argv) {
    wchar_t command[MAX_PATH], full[MAX_PATH], name[MAX_PATH];
    STARTUPINFOW startup = {sizeof startup};
    PROCESS_INFORMATION process;
    DWORD code = 0xFFFFFFFF;
    if (argc != 3) return 2;
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    swprintf(name, MAX_PATH, L"%s.dll", argv[1]);
    printf("%ls loaded=%d", argv[1], GetModuleHandleW(name) != NULL);
    swprintf(command, MAX_PATH, L"%s\\importer.exe", argv[2]);
    if (CreateProcessW(command, NULL, NULL, NULL, FALSE, 0, NULL, argv[2], &startup, &process)) {
        if (WaitForSingleObject(process.hProcess, 10000) == WAIT_TIMEOUT) TerminateProcess(process.hProcess, 0xDEAD);
        GetExitCodeProcess(process.hProcess, &code);
        printf(" import=%08lx", code);
    } else {
        printf(" import=error%lu", GetLastError());
    }
    // (The loader is in the folder itself, so the folder is its own.)
    load("bare", name, argv[2]);
    swprintf(full, MAX_PATH, L"%s\\%s", argv[2], name);
    load("path", full, argv[2]);
    printf("\n");
    return 0;
}
#endif
