/* What RegisterGPNotification and UnregisterGPNotification answer,
 * measured for #2046 (VS Code's policy watcher stops its start when
 * RegisterGPNotification fails: "Failed to register machine GP event").
 *
 * One line per call: `CASE: ret N err E`, GetLastError set to 0 before
 * each; `CASE wait: N` is WaitForSingleObject(event, 0) after it.
 *
 * cl /nologo /W3 /MT gp2046.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <userenv.h>
#include <stdio.h>
#pragma comment(lib, "userenv.lib")

static void show(const char *what, BOOL ret) {
    printf("%s: ret %d err %lu\n", what, ret, GetLastError());
}

#define CALL(what, expr) do { SetLastError(0); BOOL r_ = (expr); show(what, r_); } while (0)

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    HANDLE machine = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE user = CreateEventW(NULL, TRUE, FALSE, NULL);
    HANDLE spare = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE mutex = CreateMutexW(NULL, FALSE, NULL);
    CALL("register machine", RegisterGPNotification(machine, TRUE));
    printf("register machine wait: %lu\n", WaitForSingleObject(machine, 0));
    CALL("register user", RegisterGPNotification(user, FALSE));
    printf("register user wait: %lu\n", WaitForSingleObject(user, 0));
    CALL("register machine again", RegisterGPNotification(machine, TRUE));
    CALL("register machine as user", RegisterGPNotification(machine, FALSE));
    CALL("register null", RegisterGPNotification(NULL, TRUE));
    CALL("register invalid", RegisterGPNotification((HANDLE)(ULONG_PTR)0x12345678, TRUE));
    CALL("register mutex", RegisterGPNotification(mutex, TRUE));
    CALL("unregister machine", UnregisterGPNotification(machine));
    CALL("unregister machine again", UnregisterGPNotification(machine));
    CALL("unregister user", UnregisterGPNotification(user));
    CALL("unregister spare (never registered)", UnregisterGPNotification(spare));
    CALL("unregister null", UnregisterGPNotification(NULL));
    CALL("unregister invalid", UnregisterGPNotification((HANDLE)(ULONG_PTR)0x12345678));
    CALL("unregister mutex", UnregisterGPNotification(mutex));
    CALL("register spare", RegisterGPNotification(spare, TRUE));
    CloseHandle(spare);
    CALL("unregister spare closed", UnregisterGPNotification(spare));
    return 0;
}
