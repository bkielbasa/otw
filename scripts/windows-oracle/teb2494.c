/* teb2494.c: a thread's last error where code with GetLastError and
 * SetLastError inline finds it, fs:[0x34] in a 32-bit thread's TEB and
 * gs:[0x68] in a 64-bit one's, beside what GetLastError says (#2494), for
 * a few calls that fail and succeed, in a new thread, and for every step
 * of a pipe server with a completion port. The lines are explained in
 * notes/teb2494.md. Numbers only.
 *
 * cl /nologo /W3 /MT teb2494.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <intrin.h>
#include <stdio.h>
#include <string.h>

#ifdef _WIN64
#define IN_TEB() __readgsdword(0x68)
#define TO_TEB(v) __writegsdword(0x68, v)
#else
#define IN_TEB() __readfsdword(0x34)
#define TO_TEB(v) __writefsdword(0x34, v)
#endif

static OVERLAPPED ovs[3];
static HANDLE go, gone;

static void say(const char *what, long ret, DWORD teb)
{
    DWORD gle = GetLastError();
    printf("%s: ret %ld teb %lu gle %lu\n", what, ret, teb, gle);
}

static DWORD WINAPI second(void *p)
{
    DWORD teb = IN_TEB();
    say("thread new", 0, teb);
    SetLastError(1111);
    SetEvent(go);
    WaitForSingleObject(gone, INFINITE);
    teb = IN_TEB();
    say("thread own", 0, teb);
    (void)p;
    return 0;
}

static HANDLE port, server, client;

static void took(const char *what)
{
    DWORD bytes = 0xDEAD, teb, gle;
    ULONG_PTR key = 0xDEAD;
    OVERLAPPED *ov = NULL;
    BOOL ret;
    TO_TEB(0xDEAD);
    ret = GetQueuedCompletionStatus(port, &bytes, &key, &ov, 0);
    teb = IN_TEB();
    gle = GetLastError();
    printf("%s: ret %d teb %lu gle %lu bytes %lu key %lx ov %d\n", what, ret, teb, gle, bytes, (unsigned long)key, ov ? (int)(ov - ovs) : -1);
}

static void step(const char *what, BOOL ret, DWORD teb)
{
    say(what, ret, teb);
}

#define STEP(what, call) do { BOOL r_; DWORD t_; TO_TEB(0xDEAD); r_ = (call); t_ = IN_TEB(); step(what, r_, t_); } while (0)

int main(void)
{
    char name[64], buf[16], text[16];
    DWORD n, id, teb;
    HANDLE h, thread;

    SetLastError(1234);
    teb = IN_TEB();
    say("set by call", 0, teb);
    TO_TEB(4321);
    teb = IN_TEB();
    say("set inline", 0, teb);
    TO_TEB(0xDEAD);
    h = CreateFileA("C:\\teb2494-none", GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    teb = IN_TEB();
    say("fails", h == INVALID_HANDLE_VALUE, teb);
    go = CreateEventA(NULL, TRUE, FALSE, NULL);
    TO_TEB(0xDEAD);
    SetEvent(go);
    teb = IN_TEB();
    say("succeeds", 1, teb);
    ResetEvent(go);
    gone = CreateEventA(NULL, TRUE, FALSE, NULL);
    TO_TEB(2222);
    thread = CreateThread(NULL, 0, second, NULL, 0, &id);
    WaitForSingleObject(go, INFINITE);
    teb = IN_TEB();
    say("first own", 0, teb);
    SetEvent(gone);
    WaitForSingleObject(thread, INFINITE);

    sprintf(name, "\\\\.\\pipe\\teb2494-%lu", GetCurrentProcessId());
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 1, 64, 64, 0, NULL);
    TO_TEB(0xDEAD);
    port = CreateIoCompletionPort(server, NULL, 0x1234567, 0);
    teb = IN_TEB();
    say("port", port != NULL, teb);
    memset(ovs, 0, sizeof ovs);
    STEP("connect", ConnectNamedPipe(server, &ovs[0]));
    took("connect none");
    TO_TEB(0xDEAD);
    client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    teb = IN_TEB();
    say("open", client != INVALID_HANDLE_VALUE, teb);
    took("connect packet");
    STEP("read", ReadFile(server, buf, 5, &n, &ovs[1]));
    STEP("client write", WriteFile(client, "abcde", 5, &n, NULL));
    took("read packet");
    STEP("write", WriteFile(server, "xyz", 3, &n, &ovs[2]));
    took("write packet");
    STEP("client read", ReadFile(client, text, 3, &n, NULL));
    STEP("connect again", ConnectNamedPipe(server, &ovs[0]));
    took("connect again none");
    STEP("read ending", ReadFile(server, buf, 5, &n, &ovs[1]));
    STEP("client close", CloseHandle(client));
    took("read ending packet");
    STEP("read broken", ReadFile(server, buf, 5, &n, &ovs[1]));
    took("read broken none");
    STEP("disconnect", DisconnectNamedPipe(server));
    STEP("read disconnected", ReadFile(server, buf, 5, &n, &ovs[1]));
    STEP("write disconnected", WriteFile(server, "xyz", 3, &n, &ovs[2]));
    took("disconnected none");
    STEP("connect second", ConnectNamedPipe(server, &ovs[0]));
    client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    took("connect second packet");
    CloseHandle(client);
    CloseHandle(server);
    CloseHandle(port);
    return 0;
}
