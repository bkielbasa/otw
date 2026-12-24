/* dioctl1926.c: DeviceIoControl(FSCTL_GET_REPARSE_POINT) of a file and a
 * folder that are no reparse points, opened as Git for Windows' readlink
 * opens them (no access, every share, OPEN_EXISTING,
 * FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT), with a
 * 16 KiB buffer, a 4-byte one and none: the result, the last error and
 * what became of *lpBytesReturned (set to 0xCDCDCDCD before); and an
 * unknown control code on the file (#1926: `git init` stopped on
 * "err_win_to_posix() called without an error").
 *
 * cl /nologo /W3 dioctl1926.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <winioctl.h>
#include <stdio.h>

static BYTE buffer[16384];

static void ask(const char *what, HANDLE h, DWORD code, DWORD size, int null_out)
{
    DWORD got = 0xCDCDCDCD;
    BOOL ok;
    SetLastError(0);
    ok = DeviceIoControl(h, code, NULL, 0, null_out ? NULL : buffer, size, &got, NULL);
    printf("%s code=%08lx size=%lu ok=%d err=%lu got=%08lx\n", what, (unsigned long)code, (unsigned long)size, ok,
        (unsigned long)GetLastError(), (unsigned long)got);
}

int main(void)
{
    HANDLE file, folder;
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateDirectoryW(L"dioctl1926", NULL);
    file = CreateFileW(L"dioctl1926\\config", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(file);
    file = CreateFileW(L"dioctl1926\\config", 0, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    folder = CreateFileW(L"dioctl1926", 0, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    printf("open file=%d folder=%d\n", file != INVALID_HANDLE_VALUE, folder != INVALID_HANDLE_VALUE);
    ask("file", file, FSCTL_GET_REPARSE_POINT, sizeof(buffer), 0);
    ask("file", file, FSCTL_GET_REPARSE_POINT, 4, 0);
    ask("file", file, FSCTL_GET_REPARSE_POINT, 0, 1);
    ask("folder", folder, FSCTL_GET_REPARSE_POINT, sizeof(buffer), 0);
    ask("folder", folder, FSCTL_GET_REPARSE_POINT, 0, 1);
    ask("file-unknown", file, 0x00090FFC, sizeof(buffer), 0);
    CloseHandle(file);
    CloseHandle(folder);
    DeleteFileW(L"dioctl1926\\config");
    RemoveDirectoryW(L"dioctl1926");
    return 0;
}
