/* Native 64-bit ARM64 Windows (0xAA64 PE32+) guest test suite for OTW.
 *
 * Each C:\OTW\*.EXE guest is compiled from this file with -DGUEST_<NAME>
 * by scripts/build-arm64-guests.sh using llvm-mingw's aarch64-w64-mingw32-clang
 * without CRT startup (-nostdlib -Wl,-e,start). */

#ifdef GUEST_WINSOCK
#include <winsock2.h>
#endif

#include <windows.h>

#ifdef GUEST_SOUND
#include <mmsystem.h>
#endif

#ifdef GUEST_TRAYTEST
#include <shellapi.h>
#endif

void *memset(void *dst, int val, size_t len) {
    unsigned char *p = (unsigned char *)dst;
    while (len--) {
        *p++ = (unsigned char)val;
    }
    return dst;
}

void *memcpy(void *dst, const void *src, size_t len) {
    unsigned char *d = (unsigned char *)dst;
    const unsigned char *s = (const unsigned char *)src;
    while (len--) {
        *d++ = *s++;
    }
    return dst;
}

/* ── HELLO.EXE ─────────────────────────────────────────────────────────── */
#ifdef GUEST_HELLO
void start(void) {
    static const char msg[] = "Hello from the OTW Win95 VM!\r\n";
    DWORD written = 0;
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    WriteFile(out, msg, (DWORD)(sizeof(msg) - 1), &written, NULL);
    ExitProcess(0);
}
#endif

/* ── HELLO64.EXE ───────────────────────────────────────────────────────── */
#ifdef GUEST_HELLO64
/* Linked at ImageBase 0x140000000 with --dynamicbase: hello64_msg_ptr is
 * emitted as an absolute 64-bit pointer requiring an IMAGE_REL_BASED_DIR64
 * base relocation when OTW maps the image below 4 GiB. */
static const char hello64_msg[] = "Hello from a 64-bit program on OTW!\r\n";
const char *volatile hello64_msg_ptr = hello64_msg;

void start(void) {
    DWORD written = 0;
    const char *msg = hello64_msg_ptr;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), msg, (DWORD)(sizeof(hello64_msg) - 1), &written, NULL);
    int result = MessageBoxW(NULL, L"64-bit code is running.", L"HELLO64", MB_OK);
    ExitProcess((UINT)(result + 40));
}
#endif

/* ── SEH64.EXE ─────────────────────────────────────────────────────────── */
#ifdef GUEST_SEH64
__attribute__((noinline)) static int seh_touch(int x) {
    volatile int v = x;
    return v;
}

/* Non-leaf helper: calls seh_touch so Clang spills LR in a real .pdata frame
 * before performing an unmapped null-pointer read. */
__attribute__((noinline)) static int seh_fault_nonleaf(int x) {
    int keep = seh_touch(x);
    volatile int *null_ptr = (volatile int *)0;
    return *null_ptr + keep;
}

void start(void) {
    volatile int total = 0;
    __try {
        RaiseException(0xE0000001u, 0, 0, NULL);
        ExitProcess(1);
    } __except (GetExceptionCode() == 0xE0000001u ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) {
        total += 0x1000;
    }
    __try {
        total += seh_fault_nonleaf(1);
        ExitProcess(2);
    } __except (GetExceptionCode() == EXCEPTION_ACCESS_VIOLATION ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) {
        total += 0x234;
    }
    ExitProcess((UINT)total);
}
#endif

/* ── THREADS64.EXE ─────────────────────────────────────────────────────── */
#ifdef GUEST_THREADS64
#define THREAD_WORKERS 4
#define THREAD_ITERS 5000

static SRWLOCK thread_lock = SRWLOCK_INIT;
static HANDLE thread_start_event;
static volatile unsigned int thread_counter;

#define THREAD_PARAM_MAGIC ((ULONG_PTR)0x0A641234u)
static volatile unsigned int thread_bad_param;

static DWORD WINAPI thread_worker(LPVOID param) {
    if ((ULONG_PTR)param != THREAD_PARAM_MAGIC) {
        thread_bad_param = 1u;
        return 1;
    }
    WaitForSingleObject(thread_start_event, INFINITE);
    for (int i = 0; i < THREAD_ITERS; i++) {
        AcquireSRWLockExclusive(&thread_lock);
        thread_counter = thread_counter + 1;
        ReleaseSRWLockExclusive(&thread_lock);
    }
    return 0;
}

void start(void) {
    InitializeSRWLock(&thread_lock);
    thread_start_event = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!thread_start_event) {
        ExitProcess(2);
    }
    HANDLE handles[THREAD_WORKERS];
    for (int i = 0; i < THREAD_WORKERS; i++) {
        handles[i] = CreateThread(NULL, 0, thread_worker, (LPVOID)THREAD_PARAM_MAGIC, 0, NULL);
        if (!handles[i]) {
            ExitProcess(3);
        }
    }
    SetEvent(thread_start_event);
    WaitForMultipleObjects(THREAD_WORKERS, handles, TRUE, INFINITE);
    for (int i = 0; i < THREAD_WORKERS; i++) {
        CloseHandle(handles[i]);
    }
    CloseHandle(thread_start_event);
    ExitProcess((!thread_bad_param && thread_counter == (unsigned int)(THREAD_WORKERS * THREAD_ITERS)) ? 0u : 1u);
}
#endif

/* ── DEPNX.EXE / DEPOLD.EXE ────────────────────────────────────────────── */
#if defined(GUEST_DEPNX) || defined(GUEST_DEPOLD)
void start(void) {
    /* 1. Executable allocation: movz w0, #0x1234; ret */
    unsigned int *rwx = (unsigned int *)VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    if (!rwx) {
        ExitProcess(1);
    }
    rwx[0] = 0x52824680u; /* movz w0, #0x1234 */
    rwx[1] = 0xD65F03C0u; /* ret */
    FlushInstructionCache(GetCurrentProcess(), rwx, 8);
    unsigned int val = ((unsigned int (*)(void))(void *)rwx)();

    /* 2. Non-executable heap/virtual data page + stack thunk: ret */
    volatile unsigned int *rw = (volatile unsigned int *)VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!rw) {
        ExitProcess(2);
    }
    rw[0] = 0xD65F03C0u;
    rw[1] = 0xD65F03C0u;
    FlushInstructionCache(GetCurrentProcess(), (const void *)rw, 8);
    ((void (*)(void))(void *)rw)();

    volatile unsigned int stack_thunk[2];
    stack_thunk[0] = 0xD65F03C0u;
    stack_thunk[1] = 0xD65F03C0u;
    FlushInstructionCache(GetCurrentProcess(), (const void *)stack_thunk, 8);
    ((void (*)(void))(void *)stack_thunk)();

    ExitProcess(val + 0x10000u);
}
#endif

/* ── SPAWN.EXE ─────────────────────────────────────────────────────────── */
#ifdef GUEST_SPAWN
/* Threads TerminateThread ends (#582), and one ExitProcess meets (#583). */
static DWORD WINAPI own_code_thread(LPVOID unused) {
    (void)unused;
    for (;;) {
        __asm__ volatile("" ::: "memory");
    }
}

static DWORD WINAPI sleeping_thread(LPVOID unused) {
    (void)unused;
    for (;;) {
        Sleep(1);
    }
}

static DWORD WINAPI waiting_thread(LPVOID unused) {
    (void)unused;
    Sleep(INFINITE);
    return 0;
}

static DWORD WINAPI ticking_thread(LPVOID unused) {
    (void)unused;
    for (;;) {
        GetTickCount();
        Sleep(1);
    }
}

/* The thread left when the first ended (#594): says so, and its code is
   the process's. */
static DWORD say_last(DWORD code) {
    static const char last_msg[] = "the last thread\r\n";
    DWORD written = 0;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), last_msg, (DWORD)(sizeof(last_msg) - 1), &written, NULL);
    return code;
}

static DWORD WINAPI last_thread(LPVOID unused) {
    (void)unused;
    Sleep(300);
    return say_last(0x59);
}

static HANDLE first_handle;

static DWORD WINAPI first_ender(LPVOID unused) {
    (void)unused;
    Sleep(100);
    TerminateThread(first_handle, 2);
    if (WaitForSingleObject(first_handle, 5000) != 0) {
        ExitProcess(0x99);
    }
    DWORD code = 0;
    GetExitCodeThread(first_handle, &code);
    if (code != 2) {
        ExitProcess(0x97);
    }
    return say_last(0x5A);
}

/* Start `line` (spinner or exiter), maybe end its thread, and exit with
   its exit code. */
static void run_child(const char *command, DWORD terminate_thread_code) {
    char line[32];
    int i = 0;
    for (; command[i] && i < 31; i++) {
        line[i] = command[i];
    }
    line[i] = 0;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof(si));
    memset(&pi, 0, sizeof(pi));
    si.cb = sizeof(si);
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        ExitProcess(1);
    }
    if (terminate_thread_code) {
        Sleep(500);
        TerminateThread(pi.hThread, terminate_thread_code);
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    ExitProcess(code);
}

void start(void) {
    const char *cmd = GetCommandLineA();
    char last = 0;
    if (cmd) {
        while (*cmd) {
            last = *cmd++;
        }
    }
    if (last == 'c') {
        static const char child_msg[] = "hello from the child\r\n";
        DWORD written = 0;
        WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), child_msg, (DWORD)(sizeof(child_msg) - 1), &written, NULL);
        ExitProcess(7);
    }
    if (last == 'r') {
        char waiter_cmd[] = "C:\\OTW\\SPAWN.EXE w";
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        memset(&si, 0, sizeof(si));
        memset(&pi, 0, sizeof(pi));
        si.cb = sizeof(si);
        BOOL ok = CreateProcessA(NULL, waiter_cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
        ExitProcess(ok ? 0u : 1u);
    }
    if (last == 'w') {
        for (int i = 0; i < 60; i++) {
            Sleep(50);
        }
        ExitProcess(0);
    }
    if (last == 's') {
        /* Never ends of itself (#572). */
        for (;;) {
            GetTickCount();
        }
    }
    if (last == 'k' || last == 'j') {
        /* End three threads of its own with TerminateThread (#582). */
        HANDLE threads[3];
        threads[0] = CreateThread(NULL, 0, last == 'k' ? own_code_thread : sleeping_thread, NULL, 0, NULL);
        threads[1] = CreateThread(NULL, 0, waiting_thread, NULL, 0, NULL);
        threads[2] = CreateThread(NULL, 0, waiting_thread, NULL, CREATE_SUSPENDED, NULL);
        Sleep(300);
        for (int i = 0; i < 3; i++) {
            TerminateThread(threads[i], 3 + i);
        }
        DWORD codes = 0;
        for (int i = 0; i < 3; i++) {
            if (WaitForSingleObject(threads[i], 5000) != 0) {
                ExitProcess(0x99);
            }
            DWORD code = 0;
            GetExitCodeThread(threads[i], &code);
            codes = codes * 16 + code;
        }
        /* The last thread's end ends the process with its code. */
        TerminateThread(GetCurrentThread(), codes);
        ExitProcess(0x98);
    }
    if (last == 'x') {
        /* ExitProcess while another thread is in its calls (#583). */
        CreateThread(NULL, 0, ticking_thread, NULL, 0, NULL);
        /* A while in its own code, not in a call (one would wait for the
           lock the other thread keeps on bare metal). */
        for (volatile unsigned int i = 0; i < 0x4000000u; i++) {
        }
        ExitProcess(43);
    }
    if (last == 'y') {
        run_child("C:\\OTW\\SPAWN.EXE x", 0);
    }
    if (last == 'e') {
        /* The first thread ends while another runs (#594). */
        CreateThread(NULL, 0, last_thread, NULL, 0, NULL);
        ExitThread(1);
    }
    if (last == 'm' || last == 'n') {
        /* Another thread ends the first with TerminateThread (#594). */
        first_handle = OpenThread(THREAD_ALL_ACCESS, FALSE, GetCurrentThreadId());
        CreateThread(NULL, 0, first_ender, NULL, 0, NULL);
        if (last == 'm') {
            for (;;) {
                Sleep(INFINITE);
            }
        }
        for (;;) {
            __asm__ volatile("" ::: "memory");
        }
    }
    if (last == 'q') {
        /* TerminateThread on a thread of its own in its calls (#595). */
        HANDLE ticker = CreateThread(NULL, 0, ticking_thread, NULL, 0, NULL);
        for (volatile unsigned int i = 0; i < 0x4000000u; i++) {
        }
        TerminateThread(ticker, 46);
        if (WaitForSingleObject(ticker, 5000) != 0) {
            ExitProcess(0x99);
        }
        DWORD code = 0;
        GetExitCodeThread(ticker, &code);
        ExitProcess(code);
    }
    if (last == 'p') {
        run_child("C:\\OTW\\SPAWN.EXE q", 0);
    }
    if (last == 'z') {
        /* End a spinning program's thread from outside (#582). */
        run_child("C:\\OTW\\SPAWN.EXE s", 44);
    }
    if (last == 't') {
        /* Ends a spinning program from outside (#572). */
        char spinner_cmd[] = "C:\\OTW\\SPAWN.EXE s";
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        memset(&si, 0, sizeof(si));
        memset(&pi, 0, sizeof(pi));
        si.cb = sizeof(si);
        if (!CreateProcessA(NULL, spinner_cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
            ExitProcess(1);
        }
        Sleep(500);
        TerminateProcess(pi.hProcess, 42);
        WaitForSingleObject(pi.hProcess, INFINITE);
        DWORD code = 0;
        GetExitCodeProcess(pi.hProcess, &code);
        ExitProcess(code);
    }

    SECURITY_ATTRIBUTES sa;
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    HANDLE read_end = NULL, write_end = NULL;
    if (!CreatePipe(&read_end, &write_end, &sa, 0)) {
        ExitProcess(1);
    }
    SetHandleInformation(read_end, HANDLE_FLAG_INHERIT, 0);

    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof(si));
    memset(&pi, 0, sizeof(pi));
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = write_end;
    si.hStdError = write_end;

    char child_cmd[] = "C:\\OTW\\SPAWN.EXE c";
    if (!CreateProcessA(NULL, child_cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        ExitProcess(2);
    }
    CloseHandle(write_end);

    DWORD total = 0, got = 0;
    char buf[64];
    while (ReadFile(read_end, buf, sizeof(buf), &got, NULL) && got > 0) {
        total += got;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(read_end);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    ExitProcess(code * 1000u + total);
}
#endif

/* ── WINSOCK.EXE ───────────────────────────────────────────────────────── */
#ifdef GUEST_WINSOCK
static WSADATA ws_data;
static struct sockaddr_in ws_addr = {
    AF_INET,
    0x3930, /* htons(12345): bytes 0x30, 0x39 */
    {{ { 127, 0, 0, 1 } }},
    { 0 }
};

void start(void) {
    /* Optional port override at the end of command line after ':' or space. */
    const char *cmd = GetCommandLineA();
    if (cmd) {
        const char *last_sep = NULL;
        for (const char *p = cmd; *p; p++) {
            if (*p == ':' || *p == ' ') {
                last_sep = p + 1;
            }
        }
        if (last_sep && *last_sep >= '1' && *last_sep <= '9') {
            unsigned int port = 0;
            const char *q = last_sep;
            while (*q >= '0' && *q <= '9') {
                port = port * 10u + (unsigned int)(*q - '0');
                q++;
            }
            if (*q == '\0' && port > 0 && port <= 65535u) {
                ws_addr.sin_port = (u_short)(((port & 0xFFu) << 8) | ((port >> 8) & 0xFFu));
            }
        }
    }

    if (WSAStartup(0x0101, &ws_data) != 0) {
        ExitProcess(1);
    }
    SOCKET sock = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (sock == INVALID_SOCKET) {
        WSACleanup();
        ExitProcess(1);
    }
    if (connect(sock, (const struct sockaddr *)&ws_addr, sizeof(ws_addr)) != 0) {
        closesocket(sock);
        WSACleanup();
        ExitProcess(1);
    }
    if (send(sock, "ping", 4, 0) != 4) {
        closesocket(sock);
        WSACleanup();
        ExitProcess(1);
    }
    char reply[16];
    if (recv(sock, reply, sizeof(reply), 0) != 4 ||
        reply[0] != 'p' || reply[1] != 'i' || reply[2] != 'n' || reply[3] != 'g') {
        closesocket(sock);
        WSACleanup();
        ExitProcess(1);
    }
    closesocket(sock);
    WSACleanup();
    ExitProcess(0);
}
#endif

/* ── DISPLAY.EXE ───────────────────────────────────────────────────────── */
#ifdef GUEST_DISPLAY
static HWND disp_hwnd;
static int disp_modes;
static LONG disp_result;
static int disp_dc_count;
static int disp_dc_w;
static int disp_dc_h;
static DEVMODEA disp_dm;

static char *disp_str(char *dst, const char *s) {
    while (*s) {
        *dst++ = *s++;
    }
    return dst;
}

static char *disp_int(char *dst, int v) {
    char tmp[16];
    int n = 0;
    unsigned int u;
    if (v < 0) {
        *dst++ = '-';
        u = (unsigned int)(-(v + 1)) + 1u;
    } else {
        u = (unsigned int)v;
    }
    do {
        tmp[n++] = (char)('0' + (u % 10u));
        u /= 10u;
    } while (u != 0);
    while (n > 0) {
        *dst++ = tmp[--n];
    }
    return dst;
}

static void disp_update_title(void) {
    char buf[160];
    int cx = GetSystemMetrics(SM_CXSCREEN);
    int cy = GetSystemMetrics(SM_CYSCREEN);
    char *p = buf;
    p = disp_str(p, "modes ");
    p = disp_int(p, disp_modes);
    p = disp_str(p, " screen ");
    p = disp_int(p, cx);
    *p++ = 'x';
    p = disp_int(p, cy);
    p = disp_str(p, " change ");
    p = disp_int(p, (int)disp_result);
    p = disp_str(p, " displaychange ");
    p = disp_int(p, disp_dc_count);
    p = disp_str(p, " (");
    p = disp_int(p, disp_dc_w);
    *p++ = 'x';
    p = disp_int(p, disp_dc_h);
    *p++ = ')';
    *p = '\0';
    SetWindowTextA(disp_hwnd, buf);
}

static void disp_set_mode(DWORD w, DWORD h) {
    memset(&disp_dm, 0, sizeof(disp_dm));
    disp_dm.dmSize = sizeof(disp_dm);
    disp_dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    disp_dm.dmPelsWidth = w;
    disp_dm.dmPelsHeight = h;
    disp_result = ChangeDisplaySettingsA(&disp_dm, 0);
    disp_update_title();
}

static LRESULT CALLBACK disp_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DISPLAYCHANGE) {
        disp_dc_count++;
        disp_dc_w = (int)(LOWORD(lp));
        disp_dc_h = (int)(HIWORD(lp));
        disp_update_title();
        return 0;
    }
    if (msg == WM_CHAR) {
        if (wp == '1') disp_set_mode(1024, 768);
        else if (wp == '2') disp_set_mode(1280, 1024);
        else if (wp == '3') disp_set_mode(640, 400);
        else if (wp == '0') {
            disp_result = ChangeDisplaySettingsA(NULL, 0);
            disp_update_title();
        }
        return 0;
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

void start(void) {
    DWORD i = 0;
    for (;;) {
        memset(&disp_dm, 0, sizeof(disp_dm));
        disp_dm.dmSize = sizeof(disp_dm);
        if (!EnumDisplaySettingsA(NULL, i, &disp_dm)) {
            break;
        }
        i++;
    }
    disp_modes = (int)i;

    WNDCLASSA wc;
    memset(&wc, 0, sizeof(wc));
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = disp_wndproc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(ULONG_PTR)(COLOR_WINDOW + 1);
    wc.lpszClassName = "OTWDisplay";
    RegisterClassA(&wc);
    disp_hwnd = CreateWindowExA(0, "OTWDisplay", "Display test", WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                                120, 120, 720, 200, NULL, NULL, wc.hInstance, NULL);
    disp_update_title();
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
    ExitProcess(0);
}
#endif

/* ── ENDSESS.EXE ───────────────────────────────────────────────────────── */
#ifdef GUEST_ENDSESS
static BOOL endsess_refuse;

static LRESULT CALLBACK endsess_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_QUERYENDSESSION) {
        return endsess_refuse ? FALSE : TRUE;
    }
    if (msg == WM_ENDSESSION) {
        const char *line = wp ? "ended\r\n" : "goes on\r\n";
        DWORD len = wp ? 7u : 9u;
        HANDLE f = CreateFileA("C:\\Users\\Public\\ENDSESS.TXT", GENERIC_WRITE,
                               FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_ALWAYS,
                               FILE_ATTRIBUTE_NORMAL, NULL);
        if (f != INVALID_HANDLE_VALUE) {
            DWORD written = 0;
            SetFilePointer(f, 0, NULL, FILE_END);
            WriteFile(f, line, len, &written, NULL);
            CloseHandle(f);
        }
        return 0;
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

void start(void) {
    const char *cmd = GetCommandLineA();
    if (cmd) {
        for (const char *p = cmd; *p; p++) {
            if (p[0] == '/' && p[1] == 'r') {
                endsess_refuse = TRUE;
                break;
            }
        }
    }
    WNDCLASSA wc;
    memset(&wc, 0, sizeof(wc));
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = endsess_wndproc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(ULONG_PTR)(COLOR_WINDOW + 1);
    wc.lpszClassName = "OTWEndSession";
    RegisterClassA(&wc);
    CreateWindowExA(0, "OTWEndSession", "Session test", WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    80, 80, 260, 120, NULL, NULL, wc.hInstance, NULL);
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
    ExitProcess(0);
}
#endif

/* ── HANG.EXE ──────────────────────────────────────────────────────────── */
#ifdef GUEST_HANG
static LRESULT CALLBACK hang_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_LBUTTONDOWN || msg == WM_TIMER) {
        for (;;) {
            __asm__ volatile("" ::: "memory");
        }
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof(wc));
    wc.lpfnWndProc = hang_wndproc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(ULONG_PTR)(COLOR_WINDOW + 1);
    wc.lpszClassName = "OtwHangTest";
    RegisterClassA(&wc);
    HWND hwnd = CreateWindowExA(0, "OtwHangTest", "Hang test", WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                                120, 120, 360, 240, NULL, NULL, wc.hInstance, NULL);
    ShowWindow(hwnd, SW_SHOWNORMAL);
    UpdateWindow(hwnd);
    const char *cmd = GetCommandLineA();
    char last = 0;
    if (cmd) {
        while (*cmd) {
            last = *cmd++;
        }
    }
    if (last == 'h') {
        SetTimer(hwnd, 1, 3000, NULL);
    }
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
    ExitProcess(0);
}
#endif

/* ── SOUND.EXE ─────────────────────────────────────────────────────────── */
#ifdef GUEST_SOUND
#define SOUND_SAMPLES 5500

#pragma pack(push, 1)
static struct {
    char riff[4];
    DWORD riff_size;
    char wave_fmt[8];
    DWORD fmt_size;
    WORD format_tag;
    WORD channels;
    DWORD sample_rate;
    DWORD byte_rate;
    WORD block_align;
    WORD bits_per_sample;
    char data_id[4];
    DWORD data_size;
    short samples[SOUND_SAMPLES];
} sound_wav = {
    { 'R', 'I', 'F', 'F' },
    36 + SOUND_SAMPLES * 2,
    { 'W', 'A', 'V', 'E', 'f', 'm', 't', ' ' },
    16,
    WAVE_FORMAT_PCM,
    1,
    22050,
    44100,
    2,
    16,
    { 'd', 'a', 't', 'a' },
    SOUND_SAMPLES * 2,
    { 0 }
};
#pragma pack(pop)

void start(void) {
    for (int i = 0; i < SOUND_SAMPLES; i++) {
        sound_wav.samples[i] = (i % 50) < 25 ? (short)8000 : (short)-8000;
    }

    HANDLE ev = CreateEventA(NULL, FALSE, FALSE, NULL);
    if (!ev) ExitProcess(1);

    WAVEFORMATEX wfx;
    memset(&wfx, 0, sizeof(wfx));
    wfx.wFormatTag = WAVE_FORMAT_PCM;
    wfx.nChannels = 1;
    wfx.nSamplesPerSec = 22050;
    wfx.nAvgBytesPerSec = 44100;
    wfx.nBlockAlign = 2;
    wfx.wBitsPerSample = 16;

    HWAVEOUT dev = NULL;
    if (waveOutOpen(&dev, WAVE_MAPPER, &wfx, (DWORD_PTR)ev, 0, CALLBACK_EVENT) != MMSYSERR_NOERROR) {
        ExitProcess(2);
    }

    WAVEHDR hdr;
    memset(&hdr, 0, sizeof(hdr));
    hdr.lpData = (LPSTR)sound_wav.samples;
    hdr.dwBufferLength = SOUND_SAMPLES * 2;
    if (waveOutPrepareHeader(dev, &hdr, sizeof(hdr)) != MMSYSERR_NOERROR) ExitProcess(3);
    if (waveOutWrite(dev, &hdr, sizeof(hdr)) != MMSYSERR_NOERROR) ExitProcess(4);

    while ((*(volatile DWORD *)&hdr.dwFlags & WHDR_DONE) == 0) {
        if (WaitForSingleObject(ev, 3000) != WAIT_OBJECT_0) ExitProcess(5);
    }

    MMTIME mmt;
    memset(&mmt, 0, sizeof(mmt));
    mmt.wType = TIME_BYTES;
    if (waveOutGetPosition(dev, &mmt, sizeof(mmt)) != MMSYSERR_NOERROR ||
        mmt.u.cb != SOUND_SAMPLES * 2) {
        ExitProcess(6);
    }

    if (waveOutUnprepareHeader(dev, &hdr, sizeof(hdr)) != MMSYSERR_NOERROR) ExitProcess(7);
    if (waveOutClose(dev) != MMSYSERR_NOERROR) ExitProcess(7);

    if (!PlaySoundA((LPCSTR)&sound_wav, NULL, SND_MEMORY)) ExitProcess(8);
    CloseHandle(ev);
    ExitProcess(0);
}
#endif

/* ── TRAYTEST.EXE ──────────────────────────────────────────────────────── */
#ifdef GUEST_TRAYTEST
#define WM_OTW_TRAY 0x0401u

static NOTIFYICONDATAA tray_nid;

static LRESULT CALLBACK tray_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_OTW_TRAY) {
        if (lp == WM_LBUTTONDBLCLK) {
            memcpy(tray_nid.szTip, "Clicked", 8);
            tray_nid.uFlags = NIF_TIP;
            Shell_NotifyIconA(NIM_MODIFY, &tray_nid);
        } else if (lp == WM_RBUTTONUP) {
            Shell_NotifyIconA(NIM_DELETE, &tray_nid);
            PostQuitMessage(0);
        }
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof(wc));
    wc.lpfnWndProc = tray_wndproc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "OTWTray";
    RegisterClassA(&wc);
    HWND hwnd = CreateWindowExA(0, "OTWTray", "Tray test", 0,
                                0, 0, 0, 0, NULL, NULL, wc.hInstance, NULL);
    memset(&tray_nid, 0, sizeof(tray_nid));
    tray_nid.cbSize = sizeof(tray_nid);
    tray_nid.hWnd = hwnd;
    tray_nid.uID = 1;
    tray_nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    tray_nid.uCallbackMessage = WM_OTW_TRAY;
    tray_nid.hIcon = LoadIconA(NULL, IDI_APPLICATION);
    memcpy(tray_nid.szTip, "OTW tray test", 14);
    Shell_NotifyIconA(NIM_ADD, &tray_nid);

    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageA(&m);
    }
    ExitProcess(0);
}
#endif
