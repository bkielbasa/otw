/* Which bytes of the CONTEXT RtlVirtualUnwind writes (x64): Double
 * Commander's Free Pascal runtime unwinds into a context buffer that is
 * shorter than a whole CONTEXT while it raises its first exception
 * (follow-up of #1874).
 *
 * Built: cl /nologo /W3 /O2 unwind1874.c
 * Prints lines of
 *   CASE: written OFFSET-END ...
 * the byte ranges of a 0x4D0 + 0x100-byte buffer, filled with 0xCD and
 * given the caller's integer registers and RIP, that differ after one
 * RtlVirtualUnwind of the frame that captured them.
 */
#include <windows.h>
#include <stdio.h>

static unsigned char buffer[0x4D0 + 0x100];

static void ranges(const char *what, const unsigned char *before)
{
    int i, start = -1;
    printf("%s: written", what);
    for (i = 0; i <= (int)sizeof buffer; i++) {
        int differs = i < (int)sizeof buffer && buffer[i] != before[i];
        if (differs && start < 0) start = i;
        if (!differs && start >= 0) {
            printf(" %03X-%03X", start, i);
            start = -1;
        }
    }
    printf("\n");
}

static void unwind(const char *what, CONTEXT *captured, int whole)
{
    static unsigned char before[sizeof buffer];
    DWORD64 base = 0, frame = 0;
    PVOID data = NULL;
    PRUNTIME_FUNCTION entry;
    CONTEXT *c = (CONTEXT *)buffer;
    memset(buffer, 0xCD, sizeof buffer);
    if (whole) memcpy(buffer, captured, sizeof *captured);
    else memcpy(buffer + 0x78, (unsigned char *)captured + 0x78, 0x100 - 0x78);
    memcpy(before, buffer, sizeof buffer);
    entry = RtlLookupFunctionEntry(captured->Rip, &base, NULL);
    if (!entry) { printf("%s: no function entry\n", what); return; }
    RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c->Rip, entry, c, &data, &frame, NULL);
    ranges(what, before);
}

__declspec(noinline) static void capture(CONTEXT *c, volatile int *sink)
{
    int i;
    for (i = 0; i < 8; i++) sink[i] += i * sink[(i + 3) & 7];
    RtlCaptureContext(c);
    for (i = 0; i < 8; i++) sink[i] ^= sink[(i + 5) & 7];
}

/* Which bytes RtlCaptureContext writes into a buffer of 0xCD (0x00 the
 * second time, so that a byte written with 0xCD shows too). */
static void captures(void)
{
    static unsigned char before[sizeof buffer];
    static unsigned char seen[sizeof buffer];
    int fill, i;
    for (fill = 0; fill < 2; fill++) {
        memset(buffer, fill ? 0x00 : 0xCD, sizeof buffer);
        memcpy(before, buffer, sizeof buffer);
        RtlCaptureContext((CONTEXT *)buffer);
        for (i = 0; i < (int)sizeof buffer; i++)
            if (buffer[i] != before[i]) seen[i] = 1;
    }
    memset(buffer, 0, sizeof buffer);
    for (i = 0; i < (int)sizeof buffer; i++) buffer[i] = seen[i];
    memset(before, 0, sizeof before);
    ranges("capture", before);
    printf("capture: ContextFlags=%lX\n", ((CONTEXT *)buffer)->ContextFlags);
    RtlCaptureContext((CONTEXT *)buffer);
    printf("capture: ContextFlags=%lX MxCsr=%lX EFlags=%lX\n", ((CONTEXT *)buffer)->ContextFlags, ((CONTEXT *)buffer)->MxCsr,
           ((CONTEXT *)buffer)->EFlags);
}

int main(void)
{
    static CONTEXT captured;
    volatile int sink[8] = { 1, 2, 3, 4, 5, 6, 7, 8 };
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("CONTEXT=%X\n", (unsigned)sizeof(CONTEXT));
    captures();
    capture(&captured, sink);
    unwind("registers", &captured, 0);
    unwind("whole", &captured, 1);
    return 0;
}
