/* The DLL `img1448.c` loads (#1448): page-aligned data in each kind of
 * section, no entry point and no C runtime, so nothing writes it before
 * the probe looks. `data` (.data, initialized), `zeros` (.bss), `rwx` (a
 * section both writable and executable), `ptrs` (writable, full of
 * pointers: relocated where the DLL is loaded away from its base), `rdata`
 * (read-only), `code` (.text, calling an import: the IAT).
 *
 * cl /nologo /W3 /GS- /LD img1448d.c /link /NOENTRY /NODEFAULTLIB kernel32.lib */
#include <windows.h>

#pragma section(".rwx", read, write)
#pragma section(".ptrs", read, write)
#pragma section(".rodat", read)

__declspec(dllexport) __declspec(align(4096)) unsigned char data[0x5000] = {1, 2, 3};
__declspec(dllexport) __declspec(align(4096)) unsigned char zeros[0x3000];
__declspec(dllexport) __declspec(allocate(".rwx")) __declspec(align(4096)) unsigned char rwx[0x3000] = {0xC3};
__declspec(dllexport) __declspec(allocate(".ptrs")) __declspec(align(4096)) void *ptrs[0x2000 / sizeof(void *)] = {data, zeros, rwx};
__declspec(dllexport) __declspec(allocate(".rodat")) __declspec(align(4096)) const unsigned char rdata[0x2000] = {9};

__declspec(dllexport) DWORD code(void) {
    return GetTickCount();
}
