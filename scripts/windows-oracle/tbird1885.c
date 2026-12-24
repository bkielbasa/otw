/* Two functions Thunderbird 162 imports that OTW lacked (#1885):
 * _setmaxstdio / _getmaxstdio (the UCRT's stream limit) and
 * MapGenericMask (advapi32).
 *
 * Each line: a case, then what it gave. stdio-set N: _setmaxstdio(N)'s
 * result, errno and _getmaxstdio() afterwards (the invalid parameter
 * handler is replaced by one that returns, as the docs say then -1 and
 * EINVAL). map IN: MapGenericMask of IN with the mapping
 * {read 0x00120089, write 0x00120116, execute 0x001200A0, all 0x001F01FF}.
 *
 * cl /nologo /W3 /MD tbird1885.c advapi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <errno.h>

#pragma comment(lib, "advapi32.lib")

static void quiet(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    (void)e; (void)f; (void)file; (void)line; (void)r;
}

static void set(int n)
{
    errno = 0;
    int got = _setmaxstdio(n);
    int e = errno;
    printf("stdio-set %d ret=%d errno=%d max=%d\n", n, got, e, _getmaxstdio());
}

static void map(DWORD in)
{
    GENERIC_MAPPING m = { 0x00120089, 0x00120116, 0x001200A0, 0x001F01FF };
    DWORD mask = in;
    MapGenericMask(&mask, &m);
    printf("map 0x%08lx -> 0x%08lx\n", (unsigned long)in, (unsigned long)mask);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    _set_invalid_parameter_handler(quiet);
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    printf("stdio-default max=%d\n", _getmaxstdio());
    int cases[] = { 2048, 8192, 8193, 512, 20, 19, 4, 3, 2, 0, -1, 600, 513, 100000 };
    for (int i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++)
        set(cases[i]);
    /* Open streams: can the limit go below what is open? */
    _setmaxstdio(512);
    FILE *open[40];
    int opened = 0;
    for (int i = 0; i < 40; i++) {
        open[i] = tmpfile();
        if (open[i])
            opened++;
    }
    printf("stdio-opened %d\n", opened);
    set(20);
    set(30);
    set(50);
    for (int i = 0; i < 40; i++)
        if (open[i])
            fclose(open[i]);
    set(20);
    DWORD masks[] = { 0x80000000, 0x40000000, 0x20000000, 0x10000000, 0xF0000000, 0x02000000, 0x01000000,
                      0x0C000000, 0x08000000, 0x04000000, 0x00E00000, 0x00100000, 0x0000FFFF, 0xFFFFFFFF, 0x80000001, 0 };
    for (int i = 0; i < (int)(sizeof masks / sizeof masks[0]); i++)
        map(masks[i]);
    printf("end\n");
    return 0;
}
