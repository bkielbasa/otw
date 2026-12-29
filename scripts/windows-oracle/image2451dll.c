/* The DLL image2451.c loads (#2451): one export, nothing of the C runtime.
 *
 * cl /nologo /W3 /LD image2451dll.c */
__declspec(dllexport) int answer(void)
{
    return 2451;
}
