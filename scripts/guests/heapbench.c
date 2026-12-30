// HEAPBENCH.EXE: how many malloc and free calls a second a program gets
// (#3028). For blocks of 16, 64, 256 and 4096 bytes, on one thread and on
// eight at once, each thread allocates 64 blocks and frees them, again and
// again; then one thread allocates blocks that another frees. Every block
// is written to and checked, so a block given out twice shows.
//
//   HEAPBENCH.EXE [calls in thousands for each line, default 2000]
//
// Prints a line for each, "size threads calls milliseconds calls-a-second",
// and "heapbench: ok" at the end (or what went wrong, and exits with 1).

#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define BATCH 64
#define RING 1024

static LONG failed;

static void fail(const char *what) {
    if (InterlockedExchange(&failed, 1) == 0) {
        printf("heapbench: FAILED: %s\n", what);
        fflush(stdout);
    }
}

static double seconds(void) {
    LARGE_INTEGER now, frequency;
    QueryPerformanceCounter(&now);
    QueryPerformanceFrequency(&frequency);
    return (double)now.QuadPart / (double)frequency.QuadPart;
}

struct work {
    size_t size;
    long rounds;
    unsigned char tag;
};

static DWORD WINAPI batches(void *param) {
    struct work *work = param;
    unsigned char *blocks[BATCH];
    for (long round = 0; round < work->rounds && !failed; round++) {
        for (int i = 0; i < BATCH; i++) {
            blocks[i] = malloc(work->size);
            if (!blocks[i]) {
                fail("malloc gave no block");
                return 1;
            }
            if ((size_t)blocks[i] % 16 != 0) fail("a block is not aligned to 16 bytes");
            blocks[i][0] = work->tag;
            blocks[i][work->size - 1] = (unsigned char)i;
        }
        for (int i = 0; i < BATCH; i++) {
            if (blocks[i][0] != work->tag || blocks[i][work->size - 1] != (unsigned char)i) fail("a block was written over");
            free(blocks[i]);
        }
    }
    return 0;
}

static void line(size_t size, int threads, long calls) {
    struct work work[8];
    HANDLE handles[8];
    long rounds = calls / (2 * BATCH) / threads;
    double start = seconds();
    for (int i = 0; i < threads; i++) {
        work[i].size = size;
        work[i].rounds = rounds;
        work[i].tag = (unsigned char)(i + 1);
        handles[i] = CreateThread(NULL, 0, batches, &work[i], 0, NULL);
        if (!handles[i]) fail("CreateThread");
    }
    WaitForMultipleObjects(threads, handles, TRUE, INFINITE);
    for (int i = 0; i < threads; i++) CloseHandle(handles[i]);
    double took = seconds() - start;
    long done = rounds * 2 * BATCH * threads;
    printf("%5u bytes %d threads: %ld calls in %.0f ms, %.0f a second\n", (unsigned)size, threads, done, took * 1000, done / (took > 0 ? took : 1));
    fflush(stdout);
}

// One thread allocates, another frees: a ring of blocks between them.
static void *volatile ring[RING];
static volatile LONG put, taken;
static long handed;

static DWORD WINAPI frees(void *param) {
    (void)param;
    for (long i = 0; i < handed && !failed; i++) {
        while (taken == put) SwitchToThread();
        unsigned char *block = ring[taken % RING];
        if (block[0] != 0x5A) fail("a block from the other thread was written over");
        free(block);
        InterlockedIncrement(&taken);
    }
    return 0;
}

static void across(size_t size, long calls) {
    handed = calls / 2;
    put = taken = 0;
    double start = seconds();
    HANDLE other = CreateThread(NULL, 0, frees, NULL, 0, NULL);
    for (long i = 0; i < handed && !failed; i++) {
        while (put - taken >= RING) SwitchToThread();
        unsigned char *block = malloc(size);
        if (!block) {
            fail("malloc gave no block");
            break;
        }
        block[0] = 0x5A;
        ring[put % RING] = block;
        InterlockedIncrement(&put);
    }
    WaitForSingleObject(other, INFINITE);
    CloseHandle(other);
    double took = seconds() - start;
    printf("%5u bytes, freed by another thread: %ld calls in %.0f ms, %.0f a second\n", (unsigned)size, handed * 2, took * 1000, handed * 2 / (took > 0 ? took : 1));
    fflush(stdout);
}

// What the heap's other functions say of malloc's blocks.
static void checks(void) {
    HANDLE heap = GetProcessHeap();
    char *block = malloc(42);
    memset(block, 7, 42);
    if (_msize(block) != 42) fail("_msize of a block of 42 bytes");
    if (HeapSize(heap, 0, block) != 42) fail("HeapSize of malloc's block");
    if (!HeapValidate(heap, 0, block)) fail("HeapValidate of malloc's block");
    block = realloc(block, 3000);
    for (int i = 0; i < 42; i++)
        if (block[i] != 7) fail("realloc lost the block's bytes");
    if (!HeapFree(heap, 0, block)) fail("HeapFree of malloc's block");
    int *zeroed = calloc(25, sizeof(int));
    for (int i = 0; i < 25; i++)
        if (zeroed[i] != 0) fail("calloc's block is not zeroed");
    memset(zeroed, 0xFF, 100);
    free(zeroed);
    zeroed = calloc(25, sizeof(int));
    for (int i = 0; i < 25; i++)
        if (zeroed[i] != 0) fail("calloc's second block is not zeroed");
    free(zeroed);
    void *from_heap = HeapAlloc(heap, 0, 64);
    free(from_heap);
}

int main(int argc, char **argv) {
    long calls = (argc > 1 ? atol(argv[1]) : 2000) * 1000;
    static const size_t sizes[] = {16, 64, 256, 4096};
    checks();
    for (int s = 0; s < 4; s++) {
        line(sizes[s], 1, calls);
        line(sizes[s], 8, calls);
    }
    across(64, calls);
    checks();
    if (failed) return 1;
    printf("heapbench: ok\n");
    return 0;
}
