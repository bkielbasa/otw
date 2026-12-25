/* What GetHostNameW answers beside gethostname, measured for #2046
 * (libuv's uv_os_gethostname looks GetHostNameW up with GetProcAddress
 * and fails with ENOSYS without it; VS Code's start then ends).
 *
 * Lines: `CALL size=N: ret=R err=E same=S len=L tail=T` for gethostname
 * and GetHostNameW with a buffer of the name's length, its length + 1,
 * 256 characters, 0 and no buffer (same: the name is gethostname's;
 * len: its length in characters; tail: whether the character after it is
 * a NUL), GetLastError's 0 set before each; whether GetProcAddress finds
 * it; WSAGetLastError's answer without WSAStartup.
 *
 * cl /nologo /W3 /MT host2046.c ws2_32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "ws2_32.lib")

static char narrow[512];
static size_t length;

static void wide(const char *what, int size, BOOL buffer) {
    wchar_t name[512];
    wmemset(name, L'#', 512);
    WSASetLastError(0);
    int r = GetHostNameW(buffer ? name : NULL, size);
    int e = WSAGetLastError();
    char back[512] = {0};
    if (r == 0)
        WideCharToMultiByte(CP_ACP, 0, name, -1, back, sizeof(back), NULL, NULL);
    printf("GetHostNameW %s: ret=%d err=%d same=%d len=%u first=%s\n", what, r, e, r == 0 && strcmp(back, narrow) == 0,
           r == 0 ? (unsigned)wcslen(name) : 0, buffer && name[0] == L'#' ? "untouched" : "written");
}

static void ansi(const char *what, int size, BOOL buffer) {
    char name[512];
    memset(name, '#', sizeof(name));
    WSASetLastError(0);
    int r = gethostname(buffer ? name : NULL, size);
    printf("gethostname %s: ret=%d err=%d first=%s\n", what, r, WSAGetLastError(), buffer && name[0] == '#' ? "untouched" : "written");
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    char before[256];
    WSASetLastError(0);
    int r = gethostname(before, sizeof(before));
    printf("before startup gethostname: ret=%d err=%d\n", r, WSAGetLastError());
    wchar_t wbefore[256];
    WSASetLastError(0);
    r = GetHostNameW(wbefore, 256);
    printf("before startup GetHostNameW: ret=%d err=%d\n", r, WSAGetLastError());
    WSADATA data;
    WSAStartup(MAKEWORD(2, 2), &data);
    printf("found=%d\n", GetProcAddress(GetModuleHandleA("ws2_32.dll"), "GetHostNameW") != NULL);
    gethostname(narrow, sizeof(narrow));
    length = strlen(narrow);
    int sizes[] = {(int)length, (int)length + 1, 256, 0};
    const char *names[] = {"length", "length+1", "256", "0"};
    for (int i = 0; i < 4; i++) {
        ansi(names[i], sizes[i], TRUE);
        wide(names[i], sizes[i], TRUE);
    }
    ansi("null", 256, FALSE);
    wide("null", 256, FALSE);
    WSACleanup();
    return 0;
}
