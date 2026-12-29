/* Media Foundation's start and stop (#2799).
 *
 * Shotcut calls MFStartup as it starts. For MFPlat.DLL's MFStartup and
 * MFShutdown: the answer to every version and flag, whether they count, what
 * a call that needs the platform (MFLockPlatform, MFAllocateWorkQueue,
 * MFCreateAttributes) answers before, between and after them, and whether
 * MFStartup asks for COM.
 *
 *   cl /nologo /W3 /MT mfstart2799.c ole32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <objbase.h>
#include <stdio.h>

typedef HRESULT (WINAPI *START)(ULONG, DWORD);
typedef HRESULT (WINAPI *PLAIN)(void);
typedef HRESULT (WINAPI *QUEUE)(DWORD *);
typedef HRESULT (WINAPI *UNQUEUE)(DWORD);
typedef HRESULT (WINAPI *ATTRIBUTES)(IUnknown **, UINT32);

static START start;
static PLAIN stop, lock, unlock;
static QUEUE queue;
static UNQUEUE unqueue;
static ATTRIBUTES attributes;

static void needs(const char *when) {
    DWORD id = 0xCCCCCCCC;
    IUnknown *made = NULL;
    HRESULT hr = lock();
    printf("%s lock=%08lx", when, hr);
    if (SUCCEEDED(hr)) printf(" unlock=%08lx", unlock());
    hr = queue(&id);
    printf(" queue=%08lx", hr);
    if (SUCCEEDED(hr)) printf(" unqueue=%08lx", unqueue(id));
    else printf(" id=%08lx", id);
    hr = attributes(&made, 1);
    printf(" attributes=%08lx made=%d\n", hr, made != NULL);
    if (made) made->lpVtbl->Release(made);
}

int main(void) {
    static const ULONG versions[] = { 0, 1, 2, 0x70, 0x10070, 0x20070, 0x2006F, 0x20071, 0x20060, 0x20000, 0x30070, 0x1006F, 0x10071, 0x700002, 0xFFFFFFFF };
    static const DWORD flags[] = { 0, 1, 2, 3, 4, 8, 0x10, 0x80000000, 0xFFFFFFFF };
    int i;
    HMODULE mf = LoadLibraryA("mfplat.dll");
    if (!mf) { printf("no mfplat.dll: %lu\n", GetLastError()); return 1; }
    start = (START)GetProcAddress(mf, "MFStartup");
    stop = (PLAIN)GetProcAddress(mf, "MFShutdown");
    lock = (PLAIN)GetProcAddress(mf, "MFLockPlatform");
    unlock = (PLAIN)GetProcAddress(mf, "MFUnlockPlatform");
    queue = (QUEUE)GetProcAddress(mf, "MFAllocateWorkQueue");
    unqueue = (UNQUEUE)GetProcAddress(mf, "MFUnlockWorkQueue");
    attributes = (ATTRIBUTES)GetProcAddress(mf, "MFCreateAttributes");
    printf("found %d%d%d%d%d%d%d\n", !!start, !!stop, !!lock, !!unlock, !!queue, !!unqueue, !!attributes);

    needs("before");
    printf("stop before any start: %08lx\n", stop());
    SetLastError(0xDEAD);
    for (i = 0; i < sizeof(versions) / sizeof(versions[0]); i++) {
        HRESULT hr = start(versions[i], 0);
        printf("version %08lx: %08lx", versions[i], hr);
        if (SUCCEEDED(hr)) printf(" stop=%08lx", stop());
        printf("\n");
    }
    for (i = 0; i < sizeof(flags) / sizeof(flags[0]); i++) {
        HRESULT hr = start(0x20070, flags[i]);
        printf("flags %08lx: %08lx", flags[i], hr);
        if (SUCCEEDED(hr)) printf(" stop=%08lx", stop());
        printf("\n");
    }
    printf("start %08lx\n", start(0x20070, 0));
    needs("one start");
    printf("start again, lite %08lx\n", start(0x20070, 1));
    printf("a bad version while started %08lx\n", start(0x30070, 0));
    printf("stop %08lx\n", stop());
    needs("two starts, one stop");
    printf("stop %08lx\n", stop());
    needs("all stopped");
    printf("stop too often %08lx\n", stop());
    printf("start after it %08lx\n", start(0x20070, 0));
    needs("after a stop too often");
    printf("stop %08lx\n", stop());
    printf("last stop %08lx\n", stop());

    printf("start without COM %08lx\n", start(0x20070, 0));
    printf("CoInitializeEx apartment after it %08lx\n", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    printf("stop %08lx\n", stop());
    CoUninitialize();
    return 0;
}
