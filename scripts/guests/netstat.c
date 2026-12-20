/* NETSTAT.EXE (64-bit) and NETSTAT32.EXE (32-bit): a program that asks
 * the system whether it is on a network and on the internet, and what
 * the connection costs, every way Windows offers (#577, #574):
 *
 *   NETSTAT.EXE [SECONDS] [metered|flip]
 *
 * "metered" first counts the cable as metered (DefaultMediaCost's
 * Ethernet 2, what the network panel's switch writes), "flip" does so
 * once it listens; either puts it back (1) at the end.
 *
 * It prints:
 *   nlm: connectivity=0x40 internet=1 connected=1   (INetworkListManager)
 *   cost: 1                                         (INetworkCostManager::GetCost)
 *   network: <name> connections=1 cost=1            (GetNetworks, INetworkConnectionCost)
 *   hint: level=3 cost=1 over=0 roaming=0           (GetNetworkConnectivityHint)
 *   alive: 1 flags=1                                (IsNetworkAlive)
 *   wininet: 1 flags=2                              (InternetGetConnectedState)
 * and with SECONDS, listens that long (at most) and prints each change:
 *   event: connectivity=0x...                       (INetworkListManagerEvents)
 *   event: cost=...                                 (INetworkCostManagerEvents)
 *   event: hint level=... cost=...                  (NotifyNetworkConnectivityHintChange)
 *   event: addresses                                (NotifyAddrChange)
 * then "done". With "flip" it stops listening early, once it has been
 * told of the new cost both ways (online; offline nothing changes) and
 * 1.5 s more have passed with nothing new: the network thread looks once
 * a second, so a second telling would have come by then (#937: the
 * test's runs listened their whole 6 s).
 * Exits with 0 when every call worked.
 *
 * Built by scripts/build-netstat-guest.sh with llvm-mingw's clang,
 * without a C library; the few NLM declarations it needs are its own. */
#define COBJMACROS
#include <windows.h>
#include <objbase.h>

typedef struct { DWORD level, cost; BOOLEAN approaching, over, roaming; } HINT;
typedef void (WINAPI *HINT_CALLBACK)(void *context, HINT hint);
__declspec(dllimport) DWORD WINAPI GetNetworkConnectivityHint(HINT *hint);
__declspec(dllimport) DWORD WINAPI NotifyNetworkConnectivityHintChange(HINT_CALLBACK callback, void *context, BOOLEAN initial, HANDLE *handle);
__declspec(dllimport) DWORD WINAPI NotifyAddrChange(HANDLE *handle, OVERLAPPED *overlapped);
__declspec(dllimport) BOOL WINAPI IsNetworkAlive(DWORD *flags);
__declspec(dllimport) BOOL WINAPI InternetGetConnectedState(DWORD *flags, DWORD reserved);

static const GUID CLSID_NLM = {0xDCB00C01, 0x570F, 0x4A9B, {0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B}};
#define NLM_IID(n) {0xDCB00000 + (n), 0x570F, 0x4A9B, {0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B}}
static const GUID IID_Manager = NLM_IID(0x00);
static const GUID IID_ListEvents = NLM_IID(0x01);
static const GUID IID_CostManager = NLM_IID(0x08);
static const GUID IID_CostEvents = NLM_IID(0x09);
static const GUID IID_ConnectionCost = NLM_IID(0x0A);
static const GUID IID_Unknown = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_Container = {0xB196B284, 0xBAB4, 0x101A, {0xB6, 0x9C, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07}};

/* The interfaces as vtables of plain function pointers (IDispatch's four
 * methods are not called). */
typedef struct Obj { void **vtbl; } Obj;
typedef HRESULT (WINAPI *QI)(Obj *, const GUID *, void **);
typedef ULONG (WINAPI *REL)(Obj *);
typedef HRESULT (WINAPI *GETDW)(Obj *, DWORD *);
typedef HRESULT (WINAPI *GETBOOL)(Obj *, short *);
typedef HRESULT (WINAPI *GETCOST)(Obj *, DWORD *, void *);
typedef HRESULT (WINAPI *GETNETS)(Obj *, DWORD, Obj **);
typedef HRESULT (WINAPI *GETPTR)(Obj *, Obj **);
typedef HRESULT (WINAPI *NEXT)(Obj *, ULONG, Obj **, ULONG *);
typedef HRESULT (WINAPI *GETBSTR)(Obj *, BSTR *);
typedef HRESULT (WINAPI *FIND)(Obj *, const GUID *, Obj **);
typedef HRESULT (WINAPI *ADVISE)(Obj *, void *, DWORD *);
#define M(o, i, T) ((T)(o)->vtbl[i])

static void say(const char *text, DWORD length) {
    DWORD written;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
}

static void print(const char *text) {
    DWORD length = 0;
    while (text[length]) length++;
    say(text, length);
}

static void print_wide(const WCHAR *text) {
    char buffer[256];
    DWORD length = 0;
    while (text && text[length] && length < sizeof buffer) {
        buffer[length] = text[length] < 128 ? (char)text[length] : '?';
        length++;
    }
    say(buffer, length);
}

static void print_number(DWORD n) {
    char digits[12];
    int at = sizeof digits;
    do {
        digits[--at] = (char)('0' + n % 10);
        n /= 10;
    } while (n);
    say(digits + at, sizeof digits - at);
}

static void print_hex(DWORD n) {
    char digits[10];
    int at = sizeof digits;
    do {
        digits[--at] = "0123456789abcdef"[n & 15];
        n >>= 4;
    } while (n);
    print("0x");
    say(digits + at, sizeof digits - at);
}

static int same(const GUID *a, const GUID *b) {
    const BYTE *x = (const BYTE *)a, *y = (const BYTE *)b;
    for (int i = 0; i < 16; i++)
        if (x[i] != y[i]) return 0;
    return 1;
}

/* An event sink: IUnknown and one method that prints (both NLM sinks'
 * first own method: ConnectivityChanged(NLM_CONNECTIVITY),
 * CostChanged(DWORD, NLM_SOCKADDR *)). */
typedef struct Sink { void **vtbl; const GUID *iid; LONG refs; } Sink;

static HRESULT WINAPI sink_qi(Sink *self, const GUID *iid, void **out) {
    if (same(iid, &IID_Unknown) || same(iid, self->iid)) {
        *out = self;
        InterlockedIncrement(&self->refs);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG WINAPI sink_addref(Sink *self) { return InterlockedIncrement(&self->refs); }
static ULONG WINAPI sink_release(Sink *self) { return InterlockedDecrement(&self->refs); }
static HRESULT WINAPI connectivity_changed(Sink *self, DWORD connectivity) {
    print("event: connectivity=");
    print_hex(connectivity);
    print("\n");
    return S_OK;
}
/* How many times each sink was told (the network thread counts up). */
static volatile LONG costs_told, hints_told;

static HRESULT WINAPI cost_changed(Sink *self, DWORD cost, void *destination) {
    InterlockedIncrement(&costs_told);
    print("event: cost=");
    print_number(cost);
    print(destination ? " (a destination)\n" : "\n");
    return S_OK;
}
static HRESULT WINAPI data_plan_changed(Sink *self, void *destination) { return S_OK; }

static void *list_vtbl[] = {sink_qi, sink_addref, sink_release, connectivity_changed};
static void *cost_vtbl[] = {sink_qi, sink_addref, sink_release, cost_changed, data_plan_changed};
static Sink list_sink = {list_vtbl, &IID_ListEvents, 1};
static Sink cost_sink = {cost_vtbl, &IID_CostEvents, 1};

static void print_hint(HINT h) {
    print("level=");
    print_number(h.level);
    print(" cost=");
    print_number(h.cost);
    print(" over=");
    print_number(h.over);
    print(" roaming=");
    print_number(h.roaming);
    print("\n");
}

static void WINAPI hint_changed(void *context, HINT hint) {
    InterlockedIncrement(&hints_told);
    print(context == (void *)0x1234 ? "event: hint " : "event: hint (wrong context) ");
    print_hint(hint);
}

static const WCHAR *has_word(const WCHAR *line, const WCHAR *word) {
    for (; *line; line++) {
        int i = 0;
        while (word[i] && line[i] == word[i]) i++;
        if (!word[i]) return line;
    }
    return NULL;
}

/* In the registry's 64-bit view, which a 32-bit program asks for:
 * NetworkList is not shared between the views. The line is printed in
 * one write and before the value is set: once it is, the network thread
 * may print, and a line written in parts while it does comes out mixed
 * with its ("set: media cost event: cost=22", #937). */
static void media_cost(DWORD cost) {
    HKEY key;
    if (RegCreateKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\NetworkList\\DefaultMediaCost", 0, NULL, 0,
                        KEY_SET_VALUE | KEY_WOW64_64KEY, NULL, &key, NULL) == ERROR_SUCCESS) {
        char line[] = "set: media cost 0\n";
        line[16] = (char)('0' + cost % 10);
        say(line, sizeof line - 1);
        RegSetValueExW(key, L"Ethernet", 0, REG_DWORD, (const BYTE *)&cost, sizeof cost);
        RegCloseKey(key);
    } else {
        print("set: error\n");
    }
}

static DWORD seconds_of(const WCHAR *line) {
    /* The number after the program's name. */
    int quoted = 0;
    while (*line && (quoted || *line != L' ')) {
        if (*line == L'"') quoted = !quoted;
        line++;
    }
    while (*line == L' ') line++;
    DWORD n = 0;
    while (*line >= L'0' && *line <= L'9') n = n * 10 + (*line++ - L'0');
    return n;
}

static int advise(Obj *container, const GUID *iid, Sink *sink) {
    Obj *point = NULL;
    DWORD cookie = 0;
    if (M(container, 4, FIND)(container, iid, &point) != S_OK || !point) return 0;
    return M(point, 5, ADVISE)(point, sink, &cookie) == S_OK && cookie;
}

void start(void) {
    int failed = 0;
    DWORD seconds = seconds_of(GetCommandLineW());
    int metered = has_word(GetCommandLineW(), L" metered") != NULL;
    int flip = has_word(GetCommandLineW(), L" flip") != NULL;
    if (metered) media_cost(2);
    CoInitializeEx(NULL, COINIT_MULTITHREADED);

    Obj *manager = NULL;
    HRESULT hr = CoCreateInstance(&CLSID_NLM, NULL, CLSCTX_ALL, &IID_Manager, (void **)&manager);
    if (hr != S_OK || !manager) {
        print("nlm: error ");
        print_hex((DWORD)hr);
        print("\n");
        ExitProcess(1);
    }
    /* INetworkListManager: IUnknown 0-2, IDispatch 3-6, GetNetworks 7,
     * GetNetwork 8, GetNetworkConnections 9, GetNetworkConnection 10,
     * get_IsConnectedToInternet 11, get_IsConnected 12, GetConnectivity 13. */
    DWORD connectivity = 0;
    short internet = 0, connected = 0;
    failed |= M(manager, 13, GETDW)(manager, &connectivity) != S_OK;
    failed |= M(manager, 11, GETBOOL)(manager, &internet) != S_OK;
    failed |= M(manager, 12, GETBOOL)(manager, &connected) != S_OK;
    print("nlm: connectivity=");
    print_hex(connectivity);
    print(" internet=");
    print_number(internet != 0);
    print(" connected=");
    print_number(connected != 0);
    print("\n");

    Obj *costs = NULL;
    DWORD cost = 0xFFFF;
    failed |= M(manager, 0, QI)(manager, &IID_CostManager, (void **)&costs) != S_OK;
    if (costs) failed |= M(costs, 3, GETCOST)(costs, &cost, NULL) != S_OK;
    print("cost: ");
    print_number(cost);
    print("\n");

    /* The networks connected (NLM_ENUM_NETWORK_CONNECTED): INetwork's
     * GetName 7, GetNetworkConnections 13; the enumerators' Next 8. */
    Obj *networks = NULL;
    if (M(manager, 7, GETNETS)(manager, 1, &networks) == S_OK && networks) {
        Obj *network = NULL;
        ULONG got = 0;
        while (M(networks, 8, NEXT)(networks, 1, &network, &got) == S_OK && got == 1) {
            BSTR name = NULL;
            Obj *connections = NULL, *connection = NULL;
            ULONG count = 0, one = 0;
            DWORD connection_cost = 0xFFFF;
            M(network, 7, GETBSTR)(network, &name);
            if (M(network, 13, GETPTR)(network, &connections) == S_OK && connections) {
                while (M(connections, 8, NEXT)(connections, 1, &connection, &one) == S_OK && one == 1) {
                    Obj *c = NULL;
                    count++;
                    if (M(connection, 0, QI)(connection, &IID_ConnectionCost, (void **)&c) == S_OK && c)
                        M(c, 3, GETDW)(c, &connection_cost);
                }
            }
            print("network: ");
            print_wide(name);
            print(" connections=");
            print_number(count);
            print(" cost=");
            print_number(connection_cost);
            print("\n");
        }
    } else {
        failed = 1;
    }

    HINT hint = {0};
    failed |= GetNetworkConnectivityHint(&hint) != 0;
    print("hint: ");
    print_hint(hint);

    DWORD flags = 0;
    BOOL alive = IsNetworkAlive(&flags);
    print("alive: ");
    print_number(alive);
    print(" flags=");
    print_number(flags);
    print("\n");
    flags = 0;
    BOOL online = InternetGetConnectedState(&flags, 0);
    print("wininet: ");
    print_number(online);
    print(" flags=");
    print_number(flags);
    print("\n");

    if (seconds) {
        Obj *container = NULL;
        HANDLE notify = NULL;
        failed |= M(manager, 0, QI)(manager, &IID_Container, (void **)&container) != S_OK;
        if (container) {
            failed |= !advise(container, &IID_ListEvents, &list_sink);
            failed |= !advise(container, &IID_CostEvents, &cost_sink);
        }
        failed |= NotifyNetworkConnectivityHintChange(hint_changed, (void *)0x1234, FALSE, &notify) != 0;
        OVERLAPPED overlapped = {0};
        HANDLE handle = NULL;
        overlapped.hEvent = CreateEventW(NULL, FALSE, FALSE, NULL);
        failed |= NotifyAddrChange(&handle, &overlapped) != ERROR_IO_PENDING;
        print("listening\n");
        if (flip) media_cost(2);
        DWORD until = GetTickCount() + seconds * 1000;
        /* With "flip": since when all it waits for has come (offline,
         * nothing will: at once). */
        DWORD quiet_since = 0;
        int quiet = flip && !internet;
        if (quiet) quiet_since = GetTickCount();
        while ((LONG)(until - GetTickCount()) > 0) {
            if (flip && !quiet && costs_told && hints_told) {
                quiet = 1;
                quiet_since = GetTickCount();
            }
            if (quiet && GetTickCount() - quiet_since >= 1500) break;
            if (WaitForSingleObject(overlapped.hEvent, 100) == WAIT_OBJECT_0) {
                print("event: addresses\n");
                NotifyAddrChange(&handle, &overlapped);
            }
        }
        print("done\n");
    }
    if (metered || flip) media_cost(1);
    ExitProcess(failed);
}
