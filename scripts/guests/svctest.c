/* SVCTEST.EXE (64-bit): a small Windows service, for checking that OTW
 * starts automatic services at boot and shuts them down (#143). Its
 * program calls StartServiceCtrlDispatcherA; its ServiceMain registers a
 * HandlerEx, reports RUNNING (accepting STOP and SHUTDOWN) and waits for
 * an event the handler sets. Each step appends a line to
 * C:\Users\Public\SVCTEST.TXT: "running", then "stop" or "shutdown" for
 * the control that ended it; "not a service" (and the dispatcher's error
 * as its exit code) when it was run by hand.
 *
 * Install it with `sc create SvcTest binPath= C:\SvcTest\SVCTEST.EXE
 * start= auto` (any name: a service of its own process answers to any). */
#include "win.h"

typedef void(WINAPI *SERVICE_MAIN)(DWORD, char **);
typedef DWORD(WINAPI *HANDLER_EX)(DWORD, DWORD, void *, void *);
typedef struct {
    LPCSTR name;
    SERVICE_MAIN main;
} SERVICE_TABLE_ENTRYA;
typedef struct {
    DWORD type, state, accepted, exit_code, specific, checkpoint, hint;
} SERVICE_STATUS;

IMPORT BOOL WINAPI StartServiceCtrlDispatcherA(const SERVICE_TABLE_ENTRYA *);
IMPORT HANDLE WINAPI RegisterServiceCtrlHandlerExA(LPCSTR, HANDLER_EX, void *);
IMPORT BOOL WINAPI SetServiceStatus(HANDLE, SERVICE_STATUS *);
IMPORT HANDLE WINAPI CreateEventA(void *, BOOL, BOOL, LPCSTR);
IMPORT BOOL WINAPI SetEvent(HANDLE);
IMPORT DWORD WINAPI WaitForSingleObject(HANDLE, DWORD);
IMPORT HANDLE WINAPI CreateFileA(LPCSTR, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
IMPORT DWORD WINAPI SetFilePointer(HANDLE, LONG, LONG *, DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT BOOL WINAPI CloseHandle(HANDLE);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT void WINAPI ExitProcess(UINT);

#define SERVICE_WIN32_OWN_PROCESS 0x10
#define SERVICE_STOPPED 1
#define SERVICE_STOP_PENDING 3
#define SERVICE_RUNNING 4
#define SERVICE_ACCEPT_STOP 1
#define SERVICE_ACCEPT_SHUTDOWN 4
#define SERVICE_CONTROL_STOP 1
#define SERVICE_CONTROL_SHUTDOWN 5

static HANDLE status_handle, stop_event;
static SERVICE_STATUS status;

static void note(const char *text) {
    DWORD length = 0, written;
    while (text[length]) length++;
    /* GENERIC_WRITE, shared, OPEN_ALWAYS; appended. */
    HANDLE file = CreateFileA("C:\\Users\\Public\\SVCTEST.TXT", 0x40000000, 3, 0, 4, 0x80, 0);
    if (file == (HANDLE)(LONG_PTR)-1) return;
    SetFilePointer(file, 0, 0, 2);
    WriteFile(file, text, length, &written, 0);
    CloseHandle(file);
}

static DWORD WINAPI handler(DWORD control, DWORD type, void *data, void *context) {
    if (control == SERVICE_CONTROL_STOP || control == SERVICE_CONTROL_SHUTDOWN) {
        note(control == SERVICE_CONTROL_SHUTDOWN ? "shutdown\r\n" : "stop\r\n");
        status.state = SERVICE_STOP_PENDING;
        status.accepted = 0;
        SetServiceStatus(status_handle, &status);
        SetEvent(stop_event);
    }
    return 0;
}

static void WINAPI service_main(DWORD argc, char **argv) {
    status_handle = RegisterServiceCtrlHandlerExA("SvcTest", handler, 0);
    stop_event = CreateEventA(0, 1, 0, 0);
    status.type = SERVICE_WIN32_OWN_PROCESS;
    status.state = SERVICE_RUNNING;
    status.accepted = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN;
    SetServiceStatus(status_handle, &status);
    note("running\r\n");
    WaitForSingleObject(stop_event, 0xFFFFFFFF);
    status.state = SERVICE_STOPPED;
    SetServiceStatus(status_handle, &status);
}

static const SERVICE_TABLE_ENTRYA table[] = {{"SvcTest", service_main}, {0, 0}};

void start(void) {
    if (!StartServiceCtrlDispatcherA(table)) {
        DWORD error = GetLastError();
        note("not a service\r\n");
        ExitProcess(error);
    }
    ExitProcess(0);
}
