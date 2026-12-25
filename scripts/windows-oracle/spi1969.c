/* SystemParametersInfoW's GET actions of 0x1000 and up (#1969): the
 * BOOL ones (0x1000-0x103F, even) and the DWORD ones (0x2000-0x2027,
 * even), each read into a buffer of 16 bytes filled with 0xCD first, so
 * the line shows how many bytes the call wrote and what. Qt 6 reads
 * SPI_GETCARETWIDTH (0x2006) into an uninitialized DWORD for its text
 * cursor's width. Then the same with the A form for a few, and with a
 * NULL pvParam.
 *
 *   cl /nologo /W3 /MT spi1969.c user32.lib
 */
#include <windows.h>
#include <stdio.h>

static void one(UINT action, int ansi)
{
    BYTE buf[16];
    memset(buf, 0xCD, sizeof buf);
    SetLastError(0xDEAD);
    BOOL r = ansi ? SystemParametersInfoA(action, 0, buf, 0) : SystemParametersInfoW(action, 0, buf, 0);
    DWORD err = GetLastError();
    int written = 0;
    for (int i = 0; i < (int)sizeof buf; i++)
        if (buf[i] != 0xCD)
            written = i + 1;
    printf("%s %#06x r=%d err=%lu written=%d dword=%#lx bytes=", ansi ? "A" : "W", action, r, err, written, *(DWORD *)buf);
    for (int i = 0; i < 8; i++)
        printf("%02x", buf[i]);
    printf("\n");
}

int main(void)
{
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    for (UINT a = 0x1000; a < 0x1040; a += 2)
        one(a, 0);
    for (UINT a = 0x2000; a < 0x2028; a += 2)
        one(a, 0);
    UINT some[] = {0x1022, 0x2006, 0x2022};
    for (int i = 0; i < 3; i++)
        one(some[i], 1);
    for (int i = 0; i < 3; i++) {
        SetLastError(0xDEAD);
        BOOL r = SystemParametersInfoW(some[i], 0, NULL, 0);
        printf("null %#06x r=%d err=%lu\n", some[i], r, GetLastError());
    }
    return 0;
}
