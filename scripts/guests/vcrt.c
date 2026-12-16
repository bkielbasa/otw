/* VCRT32.EXE / VCRT64.EXE: load the Visual C++ runtime the Redistributable
 * installed and call into it (#37, #465).
 *
 * Built by scripts/build-vcrt-guests.sh with llvm-mingw for i686 and
 * x86_64. It loads msvcp140.dll by name (which brings vcruntime140.dll and
 * the universal C runtime with it), calls its _Query_perf_frequency, and
 * writes the DLL's full path, then "ok", to the file named by its first
 * argument. On 64-bit Windows the 64-bit program gets System32's DLL and
 * the 32-bit one SysWOW64's, under the same name. The exit code is 0 when
 * everything worked, else the step that failed.
 */
#include <stdio.h>
#include <windows.h>

typedef long long (*frequency_fn)(void);

int main(int argc, char **argv) {
    if (argc < 2) {
        return 9;
    }
    FILE *out = fopen(argv[1], "w");
    if (!out) {
        return 8;
    }
    HMODULE runtime = LoadLibraryA("msvcp140.dll");
    if (!runtime) {
        fprintf(out, "LoadLibrary failed: %lu\n", GetLastError());
        fclose(out);
        return 1;
    }
    char path[MAX_PATH];
    if (!GetModuleFileNameA(runtime, path, sizeof path)) {
        fclose(out);
        return 2;
    }
    fprintf(out, "%s\n", path);
    frequency_fn frequency = (frequency_fn)GetProcAddress(runtime, "_Query_perf_frequency");
    if (!frequency) {
        fprintf(out, "no _Query_perf_frequency\n");
        fclose(out);
        return 3;
    }
    if (frequency() <= 0) {
        fprintf(out, "_Query_perf_frequency gave nothing\n");
        fclose(out);
        return 4;
    }
    if (!GetModuleHandleA("vcruntime140.dll")) {
        fprintf(out, "vcruntime140.dll is not loaded\n");
        fclose(out);
        return 5;
    }
    fprintf(out, "ok\n");
    fclose(out);
    return 0;
}
