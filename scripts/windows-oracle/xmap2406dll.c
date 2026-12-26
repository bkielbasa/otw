/* The DLL xmap2406.c maps as an image (#2406): built twice, once linked
 * for a fixed address (/DYNAMICBASE:NO /BASE:0x6A000000) and once as the
 * linker makes a DLL by default (relocated by the system). It is never
 * loaded, only mapped.
 *
 * cl /nologo /W3 /LD xmap2406dll.c */
__declspec(dllexport) int otw_probe_first(void) { return 7; }
__declspec(dllexport) int otw_probe_second(void) { return 8; }
