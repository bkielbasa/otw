/* caret2027.c: what SystemParametersInfo answers for the caret's timeout
 * (#2027). Firefox asks SPI_GETCARETTIMEOUT how long a caret blinks
 * after the last input before it stays on; a TRUE with nothing written
 * left its variable as it was, and its caret blinked for good.
 *
 * Prints, one line per call: the call, its return value, GetLastError
 * (set to 0xDEAD first), and the DWORD at pvParam (0xA5A5A5A5 before).
 */
#include <windows.h>
#include <stdio.h>

#ifndef SPI_GETCARETTIMEOUT
#define SPI_GETCARETTIMEOUT 0x2022
#define SPI_SETCARETTIMEOUT 0x2023
#endif

static void get(const char *what, BOOL wide, UINT action, UINT ui, BOOL with_pointer) {
    DWORD value = 0xA5A5A5A5;
    SetLastError(0xDEAD);
    BOOL answer = wide ? SystemParametersInfoW(action, ui, with_pointer ? &value : NULL, 0)
                       : SystemParametersInfoA(action, ui, with_pointer ? &value : NULL, 0);
    DWORD error = GetLastError();
    printf("%s %s ui=%u ptr=%d -> %d error %lu value %lu (0x%08lx)\n", wide ? "W" : "A", what, ui, with_pointer, answer,
           error, value, value);
}

int main(void) {
    printf("arch %s\n", sizeof(void *) == 8 ? "x64" : "x86");
    printf("GetCaretBlinkTime %u\n", GetCaretBlinkTime());
    get("SPI_GETCARETTIMEOUT", TRUE, SPI_GETCARETTIMEOUT, 0, TRUE);
    get("SPI_GETCARETTIMEOUT", FALSE, SPI_GETCARETTIMEOUT, 0, TRUE);
    get("SPI_GETCARETTIMEOUT", TRUE, SPI_GETCARETTIMEOUT, 4, TRUE);
    get("SPI_GETCARETTIMEOUT", TRUE, SPI_GETCARETTIMEOUT, 0, FALSE);
    // The value the registry keeps, if any.
    DWORD data = 0, size = sizeof data, type = 0;
    LONG status = RegGetValueW(HKEY_CURRENT_USER, L"Control Panel\\Desktop", L"CaretTimeout", RRF_RT_ANY, &type, &data,
                               &size);
    printf("registry CaretTimeout status %ld type %lu size %lu value %lu\n", status, type, size, data);
    // A SET (uiParam the new time, not kept: fWinIni 0), read back, and
    // the old value put back.
    DWORD before = 0;
    SystemParametersInfoW(SPI_GETCARETTIMEOUT, 0, &before, 0);
    SetLastError(0xDEAD);
    BOOL set = SystemParametersInfoW(SPI_SETCARETTIMEOUT, 7000, NULL, 0);
    printf("W SPI_SETCARETTIMEOUT ui=7000 ptr=0 -> %d error %lu\n", set, GetLastError());
    get("SPI_GETCARETTIMEOUT after set", TRUE, SPI_GETCARETTIMEOUT, 0, TRUE);
    SetLastError(0xDEAD);
    set = SystemParametersInfoW(SPI_SETCARETTIMEOUT, 0, NULL, 0);
    printf("W SPI_SETCARETTIMEOUT ui=0 ptr=0 -> %d error %lu\n", set, GetLastError());
    get("SPI_GETCARETTIMEOUT after set 0", TRUE, SPI_GETCARETTIMEOUT, 0, TRUE);
    SystemParametersInfoW(SPI_SETCARETTIMEOUT, before, NULL, 0);
    get("SPI_GETCARETTIMEOUT restored", TRUE, SPI_GETCARETTIMEOUT, 0, TRUE);
    return 0;
}
