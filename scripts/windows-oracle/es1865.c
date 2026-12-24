/* RICHEDIT's EDITSTREAM as the SDK's richedit.h lays it out (#1865): its
 * size and field offsets in a 32-bit and a 64-bit program (richedit.h
 * packs its structures to 4 bytes), and an EM_STREAMIN into a RICHEDIT50W
 * control calling the program's callback with its cookie.
 *
 * Built: cl /nologo /W3 /MT es1865.c user32.lib
 */
#include <windows.h>
#include <richedit.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

static int calls;

static DWORD CALLBACK feed(DWORD_PTR cookie, LPBYTE buffer, LONG size, LONG *done)
{
    static const char text[] = "{\\rtf1 hello}";
    calls++;
    printf("callback cookie=%llx size=%ld\n", (unsigned long long)cookie, size);
    if (calls == 1) {
        memcpy(buffer, text, sizeof text - 1);
        *done = sizeof text - 1;
    } else {
        *done = 0;
    }
    return 0;
}

int main(void)
{
    EDITSTREAM es;
    HWND edit;
    char got[64];
    LRESULT r;
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u sizeof(EDITSTREAM) %u dwCookie %u dwError %u pfnCallback %u\n", (unsigned)sizeof(void *), (unsigned)sizeof es,
           (unsigned)offsetof(EDITSTREAM, dwCookie), (unsigned)offsetof(EDITSTREAM, dwError), (unsigned)offsetof(EDITSTREAM, pfnCallback));
    LoadLibraryA("msftedit.dll");
    edit = CreateWindowExW(0, L"RICHEDIT50W", L"", WS_POPUP, 0, 0, 200, 100, NULL, NULL, NULL, NULL);
    memset(&es, 0, sizeof es);
    es.dwCookie = (DWORD_PTR)0x1234;
    es.pfnCallback = feed;
    r = SendMessageW(edit, EM_STREAMIN, SF_RTF, (LPARAM)&es);
    GetWindowTextA(edit, got, sizeof got);
    printf("EM_STREAMIN -> %ld calls %d error %ld text \"%s\"\n", (long)r, calls, es.dwError, got);
    return 0;
}
