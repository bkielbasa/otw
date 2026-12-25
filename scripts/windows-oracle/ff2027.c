/* ff2027.c: how often an idle Firefox's threads wake on Windows (#2027).
 *
 *   ff2027 FIREFOX.EXE PROFILE_DIR [rounds [TIMER_LOG]]
 *
 * With TIMER_LOG, Firefox writes the timers it fires there
 * (MOZ_LOG=TimerFirings:4,timestamp; one file per process).
 *
 * Starts `FIREFOX.EXE -no-remote -profile PROFILE_DIR about:blank`
 * (MOZ_CRASHREPORTER_DISABLE=1), and for each round (default 2: the first
 * with the new profile, the second started again with the profile the
 * first left) takes two snapshots of the system's processes and threads
 * (NtQuerySystemInformation(SystemProcessInformation)) at the start and
 * end of three intervals: 30 s to 60 s, 120 s to 180 s and 300 s to 360 s
 * after the start (ROUND below is 10 * round + the interval, 0 to 2). For
 * each it prints, for every firefox.exe:
 *
 *   proc ROUND role=browser|child pid-order N cpu_ms_per_s X threads T
 *   thread ROUND role N order K switches_per_s S cpu_ms_per_s C state W
 *
 * where `order` is the thread's place by creation time (0: the process's
 * first thread, a browser's main thread), switches_per_s its context
 * switches a second (each one a wake-up from a wait or a preemption),
 * cpu_ms_per_s its kernel and user time in ms a second, and state its
 * wait reason at the second snapshot. The processes are told apart by
 * parent: the browser is the one whose parent is the process started
 * (the launcher, which ends), the children's parent is the browser.
 * Process ids and thread ids are left out (they differ each run).
 * After a round every firefox.exe of the tree is ended.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG (WINAPI *NtQuerySystemInformation_t)(ULONG, PVOID, ULONG, PULONG);

typedef struct {
    USHORT Length, MaximumLength;
    PWSTR Buffer;
} USTR;

typedef struct {
    LARGE_INTEGER KernelTime, UserTime, CreateTime;
    ULONG WaitTime;
    PVOID StartAddress;
    HANDLE UniqueProcess, UniqueThread;
    LONG Priority, BasePriority;
    ULONG ContextSwitches, ThreadState, WaitReason;
} THREAD_INFO;

typedef struct {
    ULONG NextEntryOffset, NumberOfThreads;
    LARGE_INTEGER WorkingSetPrivateSize;
    ULONG HardFaultCount, NumberOfThreadsHighWatermark;
    ULONGLONG CycleTime;
    LARGE_INTEGER CreateTime, UserTime, KernelTime;
    USTR ImageName;
    LONG BasePriority;
    HANDLE UniqueProcessId, InheritedFromUniqueProcessId;
    ULONG HandleCount, SessionId;
    ULONG_PTR UniqueProcessKey;
    SIZE_T PeakVirtualSize, VirtualSize;
    ULONG PageFaultCount;
    SIZE_T PeakWorkingSetSize, WorkingSetSize, QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage,
        QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage, PagefileUsage, PeakPagefileUsage, PrivatePageCount;
    LARGE_INTEGER ReadOperationCount, WriteOperationCount, OtherOperationCount, ReadTransferCount,
        WriteTransferCount, OtherTransferCount;
    THREAD_INFO Threads[1];
} PROC_INFO;

#define MAXT 512
#define MAXP 32

typedef struct {
    DWORD tid;
    LONGLONG create, cpu;
    ULONG switches, wait_reason, state;
} T;

typedef struct {
    DWORD pid, parent;
    LONGLONG cpu;
    int nthreads;
    T threads[MAXT];
} P;

typedef struct {
    int count;
    P procs[MAXP];
} Snap;

static NtQuerySystemInformation_t query;
static BYTE *buffer;
static ULONG buffer_size = 64 << 20;

static void snapshot(Snap *snap) {
    ULONG got = 0;
    LONG status = query(5, buffer, buffer_size, &got);
    snap->count = 0;
    if (status != 0) {
        printf("NtQuerySystemInformation failed: %08lx\n", (unsigned long)status);
        return;
    }
    for (PROC_INFO *p = (PROC_INFO *)buffer;; p = (PROC_INFO *)((BYTE *)p + p->NextEntryOffset)) {
        if (p->ImageName.Buffer && _wcsicmp(p->ImageName.Buffer, L"firefox.exe") == 0 && snap->count < MAXP) {
            P *q = &snap->procs[snap->count++];
            q->pid = (DWORD)(ULONG_PTR)p->UniqueProcessId;
            q->parent = (DWORD)(ULONG_PTR)p->InheritedFromUniqueProcessId;
            q->cpu = p->UserTime.QuadPart + p->KernelTime.QuadPart;
            q->nthreads = 0;
            for (ULONG i = 0; i < p->NumberOfThreads && q->nthreads < MAXT; i++) {
                THREAD_INFO *t = &p->Threads[i];
                T *u = &q->threads[q->nthreads++];
                u->tid = (DWORD)(ULONG_PTR)t->UniqueThread;
                u->create = t->CreateTime.QuadPart;
                u->cpu = t->UserTime.QuadPart + t->KernelTime.QuadPart;
                u->switches = t->ContextSwitches;
                u->wait_reason = t->WaitReason;
                u->state = t->ThreadState;
            }
        }
        if (!p->NextEntryOffset) {
            break;
        }
    }
}

static P *find(Snap *s, DWORD pid) {
    for (int i = 0; i < s->count; i++) {
        if (s->procs[i].pid == pid) {
            return &s->procs[i];
        }
    }
    return NULL;
}

static T *find_thread(P *p, DWORD tid) {
    for (int i = 0; i < p->nthreads; i++) {
        if (p->threads[i].tid == tid) {
            return &p->threads[i];
        }
    }
    return NULL;
}

static int by_create(const void *a, const void *b) {
    LONGLONG x = ((const T *)a)->create, y = ((const T *)b)->create;
    return x < y ? -1 : x > y;
}

static Snap first, second;

static void report(int round, DWORD launcher, double secs) {
    // (Without a launcher process the one started is the browser.)
    DWORD browser = find(&second, launcher) ? launcher : 0;
    for (int i = 0; i < second.count && !browser; i++) {
        if (second.procs[i].parent == launcher) {
            browser = second.procs[i].pid;
        }
    }
    printf("round %d browser is %s\n", round, browser == launcher ? "the process started" : "its child");
    int child = 0;
    for (int pass = 0; pass < 2; pass++) {
        for (int i = 0; i < second.count; i++) {
            P *b = &second.procs[i];
            int is_browser = b->pid == browser;
            if ((pass == 0) != is_browser || (!is_browser && b->parent != browser)) {
                continue;
            }
            P *a = find(&first, b->pid);
            if (!a) {
                printf("proc %d role=%s started within the interval\n", round, is_browser ? "browser" : "child");
                continue;
            }
            const char *role = is_browser ? "browser" : "child";
            int n = is_browser ? 0 : ++child;
            qsort(b->threads, b->nthreads, sizeof(T), by_create);
            printf("proc %d role=%s %d cpu_ms_per_s %.1f threads %d\n", round, role, n,
                   (double)(b->cpu - a->cpu) / 1e4 / secs, b->nthreads);
            for (int k = 0; k < b->nthreads; k++) {
                T *y = &b->threads[k];
                T *x = find_thread(a, y->tid);
                if (!x) {
                    printf("thread %d %s %d order %d new\n", round, role, n, k);
                    continue;
                }
                printf("thread %d %s %d order %d switches_per_s %.1f cpu_ms_per_s %.2f state %lu/%lu\n", round, role, n, k,
                       (double)(y->switches - x->switches) / secs, (double)(y->cpu - x->cpu) / 1e4 / secs,
                       y->state, y->wait_reason);
            }
        }
    }
}

static void end_tree(void) {
    Snap s;
    snapshot(&s);
    for (int i = 0; i < s.count; i++) {
        HANDLE h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, FALSE, s.procs[i].pid);
        if (h) {
            TerminateProcess(h, 0);
            WaitForSingleObject(h, 10000);
            CloseHandle(h);
        }
    }
}

int main(int argc, char **argv) {
    if (argc < 3) {
        printf("usage: ff2027 FIREFOX.EXE PROFILE_DIR [rounds]\n");
        return 2;
    }
    int rounds = argc > 3 ? atoi(argv[3]) : 2;
    query = (NtQuerySystemInformation_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQuerySystemInformation");
    buffer = (BYTE *)VirtualAlloc(NULL, buffer_size, MEM_COMMIT, PAGE_READWRITE);
    SetEnvironmentVariableA("MOZ_CRASHREPORTER_DISABLE", "1");
    if (argc > 4) {
        // Firefox's own log of each timer it fires, with its name.
        SetEnvironmentVariableA("MOZ_LOG", "TimerFirings:4,timestamp");
        SetEnvironmentVariableA("MOZ_LOG_FILE", argv[4]);
    }
    CreateDirectoryA(argv[2], NULL);
    for (int round = 1; round <= rounds; round++) {
        char line[2048];
        snprintf(line, sizeof line, "\"%s\" -no-remote -profile \"%s\" about:blank", argv[1], argv[2]);
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
            printf("CreateProcess failed: %lu\n", GetLastError());
            return 1;
        }
        // The intervals measured, in seconds after the start.
        static const int from[] = {30, 120, 300}, to[] = {60, 180, 360};
        int now = 0;
        for (int w = 0; w < 3; w++) {
            Sleep((from[w] - now) * 1000);
            snapshot(&first);
            LARGE_INTEGER f, t0, t1;
            QueryPerformanceFrequency(&f);
            QueryPerformanceCounter(&t0);
            Sleep((to[w] - from[w]) * 1000);
            snapshot(&second);
            QueryPerformanceCounter(&t1);
            now = to[w];
            double secs = (double)(t1.QuadPart - t0.QuadPart) / f.QuadPart;
            printf("round %d firefox processes %d (%d s to %d s after the start)\n", round, second.count, from[w], to[w]);
            report(round * 10 + w, pi.dwProcessId, secs);
            fflush(stdout);
        }
        end_tree();
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        Sleep(3000);
    }
    return 0;
}
