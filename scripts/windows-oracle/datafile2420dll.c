/* The DLL (and, linked into a copy of the probe, the exe) datafile2420.c
 * loads as a data file (#2420): one export and the resources of
 * datafile2420dll.rc. Its code is never run by the probe but through a
 * plain LoadLibrary (it has no DllMain of its own).
 *
 * cl /nologo /W3 /LD datafile2420dll.c dll2420.res */
__declspec(dllexport) int otw_probe_2420(void) { return 2420; }
