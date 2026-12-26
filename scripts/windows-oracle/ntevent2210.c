/* ntevent2210.c: what NTDLL's NtQueryEvent answers (#2210): the MSYS2
 * runtime's bash, started by mintty, stopped at it. For manual and
 * auto-reset events, set and not: EventBasicInformation's EventType and
 * EventState, the return length; and wrong lengths, a wrong class, a
 * NULL return length, a mutex's handle, a bad handle and an event handle
 * without EVENT_QUERY_STATE.
 *
 * cl /nologo /W3 ntevent2210.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

/* (Not in the SDK's user-mode headers.) */
#define EVENT_QUERY_STATE 0x0001

typedef LONG (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static query_fn query;

static void ask(const char *label, HANDLE h, ULONG klass, ULONG length, int with_ret)
{
    BYTE buf[32];
    memset(buf, 0xAA, sizeof buf);
    ULONG ret = 0xDEADBEEF;
    LONG status = query(h, klass, buf, length, with_ret ? &ret : NULL);
    printf("%s class=%lu len=%lu status=0x%08lx ret=0x%lx type=0x%08lx state=0x%08lx after=0x%08lx\n", label, klass, length,
        (unsigned long)status, ret, *(ULONG *)buf, *(ULONG *)(buf + 4), *(ULONG *)(buf + 8));
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    query = (query_fn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtQueryEvent");
    printf("arch %d found %d\n", (int)(sizeof(void *) * 8), query != NULL);
    HANDLE manual_off = CreateEventW(NULL, TRUE, FALSE, NULL);
    HANDLE manual_on = CreateEventW(NULL, TRUE, TRUE, NULL);
    HANDLE auto_off = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE auto_on = CreateEventW(NULL, FALSE, TRUE, NULL);
    ask("manual-off", manual_off, 0, 8, 1);
    ask("manual-on", manual_on, 0, 8, 1);
    ask("auto-off", auto_off, 0, 8, 1);
    ask("auto-on", auto_on, 0, 8, 1);
    /* The query does not reset an auto-reset event. */
    ask("auto-on-again", auto_on, 0, 8, 1);
    ask("len4", manual_on, 0, 4, 1);
    ask("len7", manual_on, 0, 7, 1);
    ask("len9", manual_on, 0, 9, 1);
    ask("len16", manual_on, 0, 16, 1);
    ask("len0", manual_on, 0, 0, 1);
    ask("class1", manual_on, 1, 8, 1);
    ask("noret", manual_on, 0, 8, 0);
    HANDLE mutex = CreateMutexW(NULL, FALSE, NULL);
    ask("mutex", mutex, 0, 8, 1);
    ask("bad", (HANDLE)(ULONG_PTR)0x7FF8, 0, 8, 1);
    ask("null", NULL, 0, 8, 1);
    HANDLE named = CreateEventW(NULL, TRUE, TRUE, L"otw-ntevent2210");
    HANDLE sync_only = OpenEventW(SYNCHRONIZE, FALSE, L"otw-ntevent2210");
    ask("synchronize-only", sync_only, 0, 8, 1);
    HANDLE query_only = OpenEventW(EVENT_QUERY_STATE, FALSE, L"otw-ntevent2210");
    ask("query-only", query_only, 0, 8, 1);
    ResetEvent(manual_on);
    ask("manual-reset", manual_on, 0, 8, 1);
    SetEvent(auto_off);
    ask("auto-set", auto_off, 0, 8, 1);
    printf("done\n");
    CloseHandle(named);
    return 0;
}
