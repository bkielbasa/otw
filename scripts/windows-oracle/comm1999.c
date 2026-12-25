/* comm1999.c: what KERNEL32's serial-port (Comm) functions answer for
 * handles that are no serial port (#1999): the MSYS2 (Cygwin) runtime
 * asks GetCommState of each standard handle that is a character device
 * to tell a serial line from a console. Per handle (CONOUT$, CONIN$, a
 * disk file, NUL, a pipe's ends, INVALID_HANDLE_VALUE, NULL) and per
 * function: its return value and GetLastError.
 *
 * cl /nologo /W3 comm1999.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

static void probe(const char *name, HANDLE h)
{
    DCB dcb;
    COMMTIMEOUTS timeouts;
    COMMPROP prop;
    COMSTAT stat;
    DWORD value = 0x12345678, errors = 0x12345678;
    BOOL r;
    printf("== %s type=%lu\n", name, h == INVALID_HANDLE_VALUE || h == NULL ? 0 : GetFileType(h));
#define SHOW(call)                                                                                                     \
    SetLastError(0xDEAD);                                                                                              \
    r = call;                                                                                                          \
    printf("%s: %d error=%lu\n", #call, r, GetLastError());
    memset(&dcb, 0xAB, sizeof dcb);
    dcb.DCBlength = sizeof dcb;
    SHOW(GetCommState(h, &dcb));
    printf("  dcb.BaudRate after: 0x%lx\n", dcb.BaudRate);
    SHOW(SetCommState(h, &dcb));
    SHOW(ClearCommError(h, &errors, &stat));
    printf("  errors after: 0x%lx\n", errors);
    SHOW(ClearCommError(h, NULL, NULL));
    SHOW(GetCommTimeouts(h, &timeouts));
    SHOW(SetCommTimeouts(h, &timeouts));
    SHOW(GetCommModemStatus(h, &value));
    printf("  modem status after: 0x%lx\n", value);
    value = 0x12345678;
    SHOW(GetCommMask(h, &value));
    printf("  mask after: 0x%lx\n", value);
    SHOW(SetCommMask(h, 0));
    memset(&prop, 0, sizeof prop);
    SHOW(GetCommProperties(h, &prop));
    SHOW(SetupComm(h, 4096, 4096));
    SHOW(PurgeComm(h, PURGE_RXCLEAR));
    SHOW(EscapeCommFunction(h, SETDTR));
    SHOW(SetCommBreak(h));
    SHOW(ClearCommBreak(h));
    SHOW(TransmitCommChar(h, 'x'));
}

int main(void)
{
    HANDLE r, w;
    HANDLE out = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE in = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE file = CreateFileW(L"comm1999.tmp", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    HANDLE nul = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (AllocConsole() || out == INVALID_HANDLE_VALUE) {
        out = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        in = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    }
    CreatePipe(&r, &w, NULL, 0);
    if (out != INVALID_HANDLE_VALUE) probe("CONOUT$", out);
    else printf("== CONOUT$ not opened: %lu\n", GetLastError());
    if (in != INVALID_HANDLE_VALUE) probe("CONIN$", in);
    probe("disk file", file);
    probe("NUL", nul);
    probe("pipe read end", r);
    probe("pipe write end", w);
    probe("INVALID_HANDLE_VALUE", INVALID_HANDLE_VALUE);
    probe("NULL", NULL);
    return 0;
}
