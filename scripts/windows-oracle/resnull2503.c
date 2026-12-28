// Where a resource asked of no module (hInstance NULL) or of the
// program's own is looked for, and by whose code it is asked (#2503).
//
// One source, built twice with resnull2503.rc: as the program
// (resnull2503-ARCH.exe, resources 1 "exe") and with -DHELPER as a DLL
// (resnull2503-ARCH.dll, resources 1 "dll" and 2 "dll2"). The same calls
// are made by the program's code and by the DLL's, with the instance
// NULL, the program's and the DLL's, for resource 1 (both have it), 2
// (the DLL alone) and 3 (none).
//
// Prints per call "CODE INSTANCE CALL ID: MARKER err N", the marker being
// the probe's own text or number of the module it came from.

#include <windows.h>
#include <prsht.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "comctl32.lib")

static wchar_t seen[64];

static INT_PTR CALLBACK dialog_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam)
{
    (void)wparam;
    if (message == WM_INITDIALOG) {
        wchar_t text[64] = L"";
        GetDlgItemTextW(window, 100, text, 64);
        lstrcpynW(seen, text, 64);
        if (lparam == 1) EndDialog(window, 7);
    }
    return 0;
}

static void say(const char *code, const char *instance, const char *call, int id, const wchar_t *text, DWORD error)
{
    printf("%s %s %s %d: %ls err %lu\n", code, instance, call, id, text, error);
}

static void calls(const char *code, const char *name, HINSTANCE h)
{
    int id;
    for (id = 1; id <= 3; id++) {
        wchar_t text[64] = L"";
        const wchar_t *pointer = NULL;
        char narrow[64] = "";
        int length;
        HRSRC found;
        HMENU menu;
        HACCEL table;
        HWND window;
        INT_PTR result;
        DWORD error;

        SetLastError(0xBEEF);
        found = FindResourceW(h, MAKEINTRESOURCEW(id), MAKEINTRESOURCEW(10));
        error = GetLastError();
        if (found) {
            const char *data = (const char *)LockResource(LoadResource(h, found));
            wsprintfW(text, L"%.4S", data ? data : "none");
        }
        say(code, name, "FindResource", id, found ? text : L"-", error);

        // (The strings 16, 32 and 48 are in blocks 2, 3 and 4.)
        SetLastError(0xBEEF);
        text[0] = 0;
        length = LoadStringW(h, id * 16, text, 64);
        say(code, name, "LoadStringW", id, length ? text : L"-", GetLastError());
        SetLastError(0xBEEF);
        length = LoadStringW(h, id * 16, (wchar_t *)&pointer, 0);
        error = GetLastError();
        lstrcpynW(text, length ? pointer : L"-", length ? length + 1 : 2);
        say(code, name, "LoadStringW0", id, text, error);
        SetLastError(0xBEEF);
        length = LoadStringA(h, id * 16, narrow, 64);
        error = GetLastError();
        wsprintfW(text, L"%S", narrow);
        say(code, name, "LoadStringA", id, length ? text : L"-", error);

        SetLastError(0xBEEF);
        menu = LoadMenuW(h, MAKEINTRESOURCEW(id));
        error = GetLastError();
        text[0] = 0;
        if (menu) GetMenuStringW(menu, 0, text, 64, MF_BYPOSITION);
        say(code, name, "LoadMenu", id, menu ? text : L"-", error);

        SetLastError(0xBEEF);
        table = LoadAcceleratorsW(h, MAKEINTRESOURCEW(id));
        error = GetLastError();
        if (table) {
            ACCEL accel = {0};
            CopyAcceleratorTableW(table, &accel, 1);
            wsprintfW(text, L"%d", accel.cmd);
        }
        say(code, name, "LoadAccelerators", id, table ? text : L"-", error);

        seen[0] = 0;
        SetLastError(0xBEEF);
        window = CreateDialogParamW(h, MAKEINTRESOURCEW(id), NULL, dialog_proc, 0);
        error = GetLastError();
        say(code, name, "CreateDialogParam", id, window ? seen : L"-", window ? 0 : error);
        if (window) DestroyWindow(window);

        seen[0] = 0;
        SetLastError(0xBEEF);
        result = DialogBoxParamW(h, MAKEINTRESOURCEW(id), NULL, dialog_proc, 1);
        error = GetLastError();
        say(code, name, "DialogBoxParam", id, result == 7 ? seen : L"-", result == 7 ? 0 : error);

        {
            PROPSHEETPAGEW page = {0};
            PROPSHEETHEADERW header = {0};
            HPROPSHEETPAGE pages[1];
            HWND sheet = NULL;
            page.dwSize = sizeof page;
            page.hInstance = h;
            page.pszTemplate = MAKEINTRESOURCEW(id);
            page.pfnDlgProc = dialog_proc;
            seen[0] = 0;
            SetLastError(0xBEEF);
            pages[0] = CreatePropertySheetPageW(&page);
            error = GetLastError();
            if (pages[0]) {
                header.dwSize = sizeof header;
                header.dwFlags = PSH_MODELESS;
                header.hInstance = GetModuleHandleW(NULL);
                header.nPages = 1;
                header.phpage = pages;
                sheet = (HWND)PropertySheetW(&header);
                error = GetLastError();
            }
            printf("%s %s PropertySheet %d: page %d sheet %d %ls\n", code, name, id, pages[0] != NULL, sheet != NULL && sheet != (HWND)-1, seen[0] ? seen : L"-");
            (void)error;
            if (sheet && sheet != (HWND)-1) DestroyWindow(sheet);
        }
    }
}

#ifdef HELPER

__declspec(dllexport) void from_dll(HINSTANCE program, HINSTANCE helper)
{
    calls("dll", "NULL", NULL);
    calls("dll", "program", program);
    calls("dll", "helper", helper);
}

#else

int main(void)
{
    char path[MAX_PATH];
    HMODULE helper;
    void (*from_dll)(HINSTANCE, HINSTANCE);
    size_t length;
    setvbuf(stdout, NULL, _IONBF, 0);
    GetModuleFileNameA(NULL, path, MAX_PATH);
    length = strlen(path);
    strcpy(path + length - 3, "dll");
    helper = LoadLibraryA(path);
    if (!helper) {
        printf("no helper %lu\n", GetLastError());
        return 1;
    }
    from_dll = (void (*)(HINSTANCE, HINSTANCE))GetProcAddress(helper, "from_dll");
    calls("exe", "NULL", NULL);
    calls("exe", "program", GetModuleHandleW(NULL));
    calls("exe", "helper", helper);
    fflush(stdout);
    from_dll(GetModuleHandleW(NULL), helper);
    printf("done\n");
    return 0;
}

#endif
