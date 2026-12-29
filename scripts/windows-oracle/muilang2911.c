/* COMCTL32's language of a process (#2911): what GetMUILanguage says before
 * and after InitMUILanguage, by the thread's UI language, on another thread,
 * and what both do to the last error. One case per process: argument 1.
 *
 * cl /nologo /W3 /MT muilang2911.c comctl32.lib, once as it is (COMCTL32
 * version 5) and once with /DV6 (version 6 by its manifest).
 */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <stdlib.h>

#ifdef V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#define VERSION 6
#else
#define VERSION 5
#endif

static void get(const char *when)
{
    LANGID lang;
    DWORD error;
    SetLastError(0xBEEF);
    lang = GetMUILanguage();
    error = GetLastError();
    printf("v%d %s: get %04X err %lX\n", VERSION, when, lang, error);
}

static void init(LANGID lang)
{
    DWORD error;
    char when[40];
    SetLastError(0xBEEF);
    InitMUILanguage(lang);
    error = GetLastError();
    sprintf(when, "init %04X err %lX", lang, error);
    get(when);
}

static DWORD WINAPI other(void *unused)
{
    (void)unused;
    get("other thread");
    init(0x0410);
    return 0;
}

int main(int argc, char **argv)
{
    static const LANGID langs[] = {0x0407, 0x0409, 0x0415, 0x0007, 0x0400, 0x0800, 0x0C00, 0x7777, 0xFFFF, 0x0000, 0x0407, 0x0000};
    int i, which = argc > 1 ? atoi(argv[1]) : 0;
    HANDLE thread;
    setvbuf(stdout, NULL, _IONBF, 0);
    switch (which) {
    case 0:
        printf("v%d languages: user ui %04X system ui %04X thread ui %04X\n", VERSION, GetUserDefaultUILanguage(), GetSystemDefaultUILanguage(), GetThreadUILanguage());
        get("case 0 at first");
        for (i = 0; i < (int)(sizeof langs / sizeof langs[0]); i++)
            init(langs[i]);
        break;
    case 1:
        /* The thread's UI language, before anything was asked. */
        SetThreadUILanguage(0x0407);
        printf("v%d case 1 thread ui %04X\n", VERSION, GetThreadUILanguage());
        get("case 1 at first");
        SetThreadUILanguage(0x0409);
        get("case 1 thread back");
        break;
    case 2:
        init(0x0407);
        thread = CreateThread(NULL, 0, other, NULL, 0, NULL);
        WaitForSingleObject(thread, 10000);
        get("case 2 after the other thread");
        break;
    }
    return 0;
}
