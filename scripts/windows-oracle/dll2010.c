/* dll2010.c: are the system DLLs ArtCraft's Craft programs import (#2010)
 * in Windows' System32, with the functions they import? WordCraft,
 * VectorCraft and DesignCraft import seven functions of prntvpt.dll (the
 * print ticket API), GridCraft PdfCreateRenderer of Windows.Data.Pdf.dll.
 * And what PTOpenProvider says for a printer there is not, and for the
 * runner's own "Microsoft Print to PDF".
 *
 * cl /nologo /W3 dll2010.c
 */
#include <windows.h>
#include <stdio.h>

typedef HRESULT(WINAPI *PTOPEN)(PCWSTR, DWORD, HANDLE *);
typedef HRESULT(WINAPI *PTCLOSE)(HANDLE);

static void dll(const wchar_t *name, const char *const *functions) {
    wchar_t path[MAX_PATH];
    HMODULE module = LoadLibraryW(name);
    if (!module) {
        printf("%ls: not loaded, error %lu\n", name, GetLastError());
        return;
    }
    GetModuleFileNameW(module, path, MAX_PATH);
    /* The folder only from System32 on: the Windows folder differs. */
    {
        const wchar_t *tail = wcsstr(path, L"\\System32\\");
        if (!tail) tail = wcsstr(path, L"\\SysWOW64\\");
        if (!tail) tail = wcsstr(path, L"\\system32\\");
        if (!tail) tail = wcsstr(path, L"\\SysWow64\\");
        printf("%ls: loaded from %ls\n", name, tail ? tail : L"(another folder)");
    }
    for (; *functions; functions++) {
        printf("  %s: %s\n", *functions, GetProcAddress(module, *functions) ? "exported" : "missing");
    }
}

static void open_provider(HMODULE module, const wchar_t *printer) {
    PTOPEN open = (PTOPEN)GetProcAddress(module, "PTOpenProvider");
    PTCLOSE close = (PTCLOSE)GetProcAddress(module, "PTCloseProvider");
    HANDLE provider = (HANDLE)(ULONG_PTR)0x1234;
    HRESULT hr;
    if (!open || !close) return;
    hr = open(printer, 1, &provider);
    printf("PTOpenProvider(\"%ls\", 1): 0x%08lx, handle %s\n", printer, (unsigned long)hr,
           provider == (HANDLE)(ULONG_PTR)0x1234 ? "untouched" : provider ? "set" : "NULL");
    if (SUCCEEDED(hr)) printf("PTCloseProvider: 0x%08lx\n", (unsigned long)close(provider));
}

int main(void) {
    static const char *const prntvpt[] = {"PTOpenProvider", "PTCloseProvider", "PTConvertDevModeToPrintTicket",
        "PTConvertPrintTicketToDevMode", "PTGetPrintCapabilities", "PTMergeAndValidatePrintTicket", "PTReleaseMemory", 0};
    static const char *const pdf[] = {"PdfCreateRenderer", 0};
    HMODULE module;
    printf("pointer size %u\n", (unsigned)sizeof(void *));
    dll(L"prntvpt.dll", prntvpt);
    dll(L"Windows.Data.Pdf.dll", pdf);
    module = LoadLibraryW(L"prntvpt.dll");
    if (module) {
        open_provider(module, L"No Such Printer 2010");
        open_provider(module, L"Microsoft Print to PDF");
    }
    return 0;
}
