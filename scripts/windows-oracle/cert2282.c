/* What CertCloseStore sets of the events taken with
 * CERT_STORE_CTRL_NOTIFY_CHANGE (#2282). `cert2220.c b` used one event for
 * every closing, in one process; here each case is a process of its own,
 * each store has its own event, every closing is followed by a wait, and
 * each case is run RUNS times.
 *
 * It touches one store of the current user's of its own (`OTW2282`), made
 * before the cases and removed after them.
 *
 * A child prints `case NAME:` and a list of `WHAT=STATE`, STATE being `now`
 * (set when the call returned), `later` (set within 2 s) or `never`; the
 * parent prints each distinct line with the number of runs that gave it.
 *
 * cl /nologo /W3 /MT cert2282.c
 * cert2282.exe > cert2282.txt */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define WINVER 0x0A00
#include <windows.h>
#include <wincrypt.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "crypt32.lib")
#pragma comment(lib, "advapi32.lib")

#define STORE L"OTW2282"
#define STORE_KEY L"Software\\Microsoft\\SystemCertificates\\OTW2282"
#define RUNS 20

static char line[1024];

static void say(const char *what, const char *value) {
    size_t n = strlen(line);
    snprintf(line + n, sizeof line - n, " %s=%s", what, value);
}

static HANDLE event(void) {
    return CreateEventW(NULL, FALSE, FALSE, NULL);
}

/* The event's state (auto-reset: taken by looking). */
static void look(const char *what, HANDLE e) {
    if (WaitForSingleObject(e, 0) == WAIT_OBJECT_0) say(what, "now");
    else say(what, WaitForSingleObject(e, 2000) == WAIT_OBJECT_0 ? "later" : "never");
}

static HCERTSTORE sys_store(void) {
    return CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, STORE);
}

static HCERTSTORE reg_store(void) {
    return CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0,
                         CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG, STORE);
}

static HCERTSTORE collection_of(HCERTSTORE first, HCERTSTORE second) {
    HCERTSTORE c = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    if (first) CertAddStoreToCollection(c, first, 0, 0);
    if (second) CertAddStoreToCollection(c, second, 0, 0);
    return c;
}

static void take(HCERTSTORE s, DWORD code, HANDLE e) {
    if (!CertControlStore(s, 0, code, &e)) say("control", "failed");
}

static void close_store(const char *what, HCERTSTORE s) {
    if (!CertCloseStore(s, 0)) say(what, "failed");
}

/* One store, one event: taken by `code`, `pause` ms, closed. */
static void one(HCERTSTORE s, DWORD code, DWORD pause, BOOL cancel) {
    HANDLE e = event();
    take(s, code, e);
    if (cancel) take(s, CERT_STORE_CTRL_CANCEL_NOTIFY, e);
    if (pause) Sleep(pause);
    if (WaitForSingleObject(e, 0) == WAIT_OBJECT_0) say("before", "set");
    close_store("close", s);
    look("closed", e);
}

/* A change through another handle: the key's value written. */
static void change(void) {
    HKEY key;
    static DWORD n;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, STORE_KEY, 0, KEY_SET_VALUE, &key) != 0) {
        say("change", "failed");
        return;
    }
    n = GetTickCount() ^ GetCurrentProcessId();
    RegSetValueExW(key, L"otw2282", 0, REG_DWORD, (const BYTE *)&n, sizeof n);
    RegCloseKey(key);
}

static void run_case(const char *name) {
    HANDLE e1 = event(), e2 = event(), e3 = event();
    HCERTSTORE s, s2, c;

    if (!strcmp(name, "system")) one(sys_store(), CERT_STORE_CTRL_NOTIFY_CHANGE, 0, FALSE);
    else if (!strcmp(name, "system-paused")) one(sys_store(), CERT_STORE_CTRL_NOTIFY_CHANGE, 500, FALSE);
    else if (!strcmp(name, "system-resync")) one(sys_store(), CERT_STORE_CTRL_RESYNC, 0, FALSE);
    else if (!strcmp(name, "system-resync-paused")) one(sys_store(), CERT_STORE_CTRL_RESYNC, 500, FALSE);
    else if (!strcmp(name, "registry")) one(reg_store(), CERT_STORE_CTRL_NOTIFY_CHANGE, 0, FALSE);
    else if (!strcmp(name, "registry-paused")) one(reg_store(), CERT_STORE_CTRL_NOTIFY_CHANGE, 500, FALSE);
    else if (!strcmp(name, "cancelled")) one(sys_store(), CERT_STORE_CTRL_NOTIFY_CHANGE, 0, TRUE);
    else if (!strcmp(name, "cancelled-paused")) one(sys_store(), CERT_STORE_CTRL_NOTIFY_CHANGE, 500, TRUE);
    else if (!strcmp(name, "collection-first") || !strcmp(name, "collection-first-registry")) {
        /* The collection's event: the collection closed, then its store. */
        s = !strcmp(name, "collection-first") ? sys_store() : reg_store();
        c = collection_of(s, NULL);
        take(c, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        Sleep(500);
        close_store("close", c);
        look("collection-closed", e1);
        close_store("close", s);
        look("store-closed", e1);
    } else if (!strcmp(name, "store-first") || !strcmp(name, "store-first-registry")) {
        /* The collection's event: its store closed, then the collection. */
        s = !strcmp(name, "store-first") ? sys_store() : reg_store();
        c = collection_of(s, NULL);
        take(c, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        Sleep(500);
        close_store("close", s);
        look("store-closed", e1);
        close_store("close", c);
        look("collection-closed", e1);
    } else if (!strcmp(name, "duplicate")) {
        s = sys_store();
        s2 = CertDuplicateStore(s);
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        Sleep(500);
        close_store("close", s2);
        look("first-close", e1);
        close_store("close", s);
        look("last-close", e1);
    } else if (!strcmp(name, "two-stores")) {
        /* Two stores, an event each: whose is set by which closing. */
        s = sys_store();
        s2 = sys_store();
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        take(s2, CERT_STORE_CTRL_NOTIFY_CHANGE, e2);
        Sleep(500);
        close_store("close", s);
        look("a-closed-a", e1);
        look("a-closed-b", e2);
        close_store("close", s2);
        look("b-closed-a", e1);
        look("b-closed-b", e2);
    } else if (!strcmp(name, "in-turn")) {
        /* Closings one after another in one process. */
        int i;
        HANDLE *es[3];
        es[0] = &e1, es[1] = &e2, es[2] = &e3;
        for (i = 0; i < 3; i++) {
            static const char *names[3] = {"first", "second", "third"};
            s = sys_store();
            take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, *es[i]);
            close_store("close", s);
            look(names[i], *es[i]);
        }
        look("first-again", e1);
        look("second-again", e2);
    } else if (!strcmp(name, "after-change")) {
        /* The key's change sets the event; taken again, then closed. */
        s = sys_store();
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        change();
        look("changed", e1);
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e2);
        Sleep(500);
        close_store("close", s);
        look("closed-old", e1);
        look("closed-new", e2);
    } else if (!strcmp(name, "two-changes")) {
        /* An event a change has set: does the next change set it again? */
        s = sys_store();
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        change();
        look("changed", e1);
        Sleep(200);
        change();
        look("changed-again", e1);
        close_store("close", s);
        look("closed", e1);
    } else if (!strcmp(name, "taken-again")) {
        /* Another event taken after the change: what the next change sets. */
        s = sys_store();
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        change();
        look("changed", e1);
        Sleep(200);
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e2);
        change();
        look("changed-again-old", e1);
        look("changed-again-new", e2);
        close_store("close", s);
        look("closed-old", e1);
        look("closed-new", e2);
    } else if (!strcmp(name, "change-cancel")) {
        /* A set event cancelled before the closing. */
        s = sys_store();
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        change();
        look("changed", e1);
        take(s, CERT_STORE_CTRL_CANCEL_NOTIFY, e1);
        close_store("close", s);
        look("closed", e1);
    } else if (!strcmp(name, "removed") || !strcmp(name, "removed-open")) {
        /* The collection's event: its store taken out of it, held by the
         * collection alone (closed before) or by the program too. */
        BOOL open = !strcmp(name, "removed-open");
        s = sys_store();
        c = collection_of(s, NULL);
        take(c, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        Sleep(500);
        if (!open) {
            close_store("close", s);
            look("store-closed", e1);
        }
        CertRemoveStoreFromCollection(c, s);
        look("removed", e1);
        if (open) {
            close_store("close", s);
            look("store-closed", e1);
        }
        close_store("close", c);
        look("collection-closed", e1);
    } else if (!strcmp(name, "collection-two")) {
        /* One event for a collection of two stores, freed in turn. */
        s = sys_store();
        s2 = sys_store();
        c = collection_of(s, s2);
        take(c, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        Sleep(500);
        close_store("close", c);
        look("collection-closed", e1);
        close_store("close", s);
        look("a-closed", e1);
        close_store("close", s2);
        look("b-closed", e1);
    } else if (!strcmp(name, "exit-thread")) {
        /* Nothing closed: does anything set the event by itself? */
        s = sys_store();
        take(s, CERT_STORE_CTRL_NOTIFY_CHANGE, e1);
        look("untouched", e1);
    } else {
        say("unknown", "case");
    }
}

static const char *const cases[] = {
    "system", "system-paused", "system-resync", "system-resync-paused", "registry", "registry-paused",
    "cancelled", "cancelled-paused", "collection-first", "collection-first-registry", "store-first",
    "store-first-registry", "duplicate", "two-stores", "in-turn", "after-change", "exit-thread",
    "two-changes", "taken-again", "change-cancel", "removed", "removed-open", "collection-two",
};

/* A child of the case; its line. */
static void spawn(const char *name, char *out, DWORD size) {
    wchar_t self[MAX_PATH], command[MAX_PATH + 64];
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    HANDLE r, w;
    DWORD n, total = 0;

    strcpy(out, "no child");
    GetModuleFileNameW(NULL, self, MAX_PATH);
    swprintf(command, MAX_PATH + 64, L"\"%ls\" %hs", self, name);
    if (!CreatePipe(&r, &w, &sa, 0)) return;
    SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = w;
    if (!CreateProcessW(self, command, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) return;
    CloseHandle(w);
    while (total < size - 1 && ReadFile(r, out + total, size - 1 - total, &n, NULL) && n) total += n;
    out[total] = 0;
    out[strcspn(out, "\r\n")] = 0;
    if (WaitForSingleObject(pi.hProcess, 60000) != WAIT_OBJECT_0) strcpy(out, "child hung");
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    CloseHandle(r);
}

int main(int argc, char **argv) {
    static char seen[RUNS][1024];
    int count[RUNS], kinds, i, k, run;
    HCERTSTORE s;
    char out[1024];

    if (argc > 1) {
        snprintf(line, sizeof line, "case %s:", argv[1]);
        run_case(argv[1]);
        puts(line);
        return 0;
    }
    printf("pointer size: %u; runs of each case: %d\n", (unsigned)sizeof(void *), RUNS);
    s = sys_store();
    if (s) CertCloseStore(s, 0);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        kinds = 0;
        for (run = 0; run < RUNS; run++) {
            spawn(cases[i], out, sizeof out);
            for (k = 0; k < kinds && strcmp(seen[k], out); k++) {}
            if (k == kinds) strcpy(seen[kinds], out), count[kinds++] = 0;
            count[k]++;
        }
        for (k = 0; k < kinds; k++) printf("%d x %s\n", count[k], seen[k]);
        fflush(stdout);
    }
    CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_DELETE_FLAG, STORE);
    RegDeleteTreeW(HKEY_CURRENT_USER, STORE_KEY);
    RegDeleteKeyW(HKEY_CURRENT_USER, STORE_KEY);
    printf("done\n");
    return 0;
}
