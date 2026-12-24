/* What OLE32 does with an interface handed to another apartment (#1622):
 *
 *   x       an object's IPersist marshalled in its apartment (STA or MTA)
 *           with CoMarshalInterThreadInterfaceInStream and had in another
 *           (STA or MTA): what CoGetInterfaceAndReleaseStream gives (the
 *           object or a proxy), which thread a call through it runs on
 *           and in which kind of apartment, what QueryInterface of the
 *           proxy answers for IIDs the object has (with and without a
 *           marshaller) and lacks and for the proxy manager's own, the
 *           identity, AddRef/Release's answers, IDispatch's methods
 *           through the proxy (a BSTR argument copied or not), the
 *           object's reference count at each step;
 *   wait    a call into an STA that does not look for messages for a while
 *           (the call waits), what message the STA's loop then gets and
 *           whether the call ran before DispatchMessage;
 *   pump    an STA caller waiting in a call: whether a message another
 *           thread sends it, one posted to it, and a call back into its
 *           apartment are carried out meanwhile;
 *   dead    a proxy of an apartment that ended;
 *   git     the global interface table across apartments;
 *   ctx     CoMarshalInterface with MSHCTX_LOCAL and DIFFERENTMACHINE
 *           data had in another apartment of the process;
 *   tlb     an [oleautomation] interface of a type library registered for
 *           the user (no proxy DLL): integers, a double and an interface
 *           pointer out, through the proxy;
 *   ps      CoGetPSClsid of system interfaces, the probe's own and the
 *           type library's;
 *   arg     (#1671) the arguments of calls through a proxy: IDispatch::
 *           Invoke's DISPPARAMS (an interface of the caller's apartment, a
 *           BSTR, a SAFEARRAY, VT_BYREF values) and its result (the
 *           callee's interface, the caller's own object, a BSTR, an
 *           array), an interface the callee keeps and calls later, and an
 *           [oleautomation] interface's in, out and in/out parameters:
 *           what the callee sees (the same pointer, a copy, a proxy) and
 *           what comes back;
 *   sec     (#1670) the proxy manager's interfaces on a proxy:
 *           CoSetProxyBlanket, CoQueryProxyBlanket, CoCopyProxy,
 *           IClientSecurity, IMultiQI, IRpcOptions, ICallFactory, IMarshal,
 *           IProxyManager, and the same on an object that is no proxy;
 *   mta     (#1669) which thread a call into the multithreaded apartment
 *           runs on (vs the caller, the object's thread, a thread that
 *           joined the MTA, the call before), what the callee sees there
 *           (CoGetApartmentType, CoGetCallerTID, CoGetCurrentProcess,
 *           CoGetContextToken) from an STA, the MTA and a thread in no
 *           apartment (the implicit MTA), and for an STA object the same;
 *           two STA callers at once; what an STA caller waiting for the MTA
 *           carries out (sent and posted messages, a call back into it); a
 *           call when the MTA has ended;
 *   cbk     (#1674) IContextCallback::ContextCallback of another
 *           apartment's context (STA and MTA, from STA, MTA and no
 *           apartment): which thread the callback runs on and what it
 *           sees, its ComCallData, the IIDs and methods taken, its HRESULT;
 *           an STA that does not pump; one that ends (CoUninitialize) with
 *           a callback or a call pending; one that ended; the context's
 *           IComThreadingInfo called from another thread; what a thread
 *           is in after CoUninitialize; a GIT entry of an STA that ended;
 *   ini     (#1738, alone with `com1622 ini`) what CoInitializeEx,
 *           CoInitialize, OleInitialize, CoUninitialize and
 *           OleUninitialize answer and leave (CoGetApartmentType after
 *           each): the same model again, the other model, OleInitialize
 *           after the MTA, the count it takes to leave, CoUninitialize
 *           with nothing to undo, COINIT flags beyond the model and a
 *           reserved pointer, a thread in the implicit MTA, and
 *           CoIncrementMTAUsage / CoDecrementMTAUsage;
 *   xp      (#1673, also alone with `com1622 xp [child.exe]`) marshalled
 *           data of another process: a child process (this program, or
 *           the one named: the other bitness) marshals its STA's object
 *           with MSHCTX_LOCAL (normal and table-strong) and MSHCTX_INPROC;
 *           the parent unmarshals it: the OBJREF's public references and
 *           bindings, a call (which process, thread and apartment it runs
 *           on, CoGetCallerTID there), AddRef/Release and the child's
 *           count, QueryInterface, IDispatch::Invoke with a BSTR, a child
 *           not looking at its messages (the call waits; a message sent or
 *           posted to the caller meanwhile), CoDisconnectObject in the
 *           child, the child's death with a proxy held, its data after;
 *   ls      (#1793, also alone with `com1622 ls`) CoCreateInstance and
 *           CoGetClassObject with CLSCTX_LOCAL_SERVER of classes whose
 *           LocalServer32 is this program (`com1622 ls-server MODE`):
 *           not registered, a missing program, no command line, a server
 *           COM starts (the command line it gets, its token), one already
 *           running, REGCLS_SINGLEUSE, REGCLS_SUSPENDED resumed later, a
 *           server that revokes its class, dies, or ends before it
 *           registers; the process's own LOCAL_SERVER registrations (each
 *           REGCLS flavour) had in the process; CoAddRefServerProcess;
 *   rot     (#1794, also alone with `com1622 rot`) the running object
 *           table between this process and a child (`com1622 rot-child`):
 *           Register's flags and answers for file, item, composite and
 *           class monikers, IsRunning, GetObject (a call through it),
 *           NoteChangeTime / GetTimeOfLastChange, EnumRunning's order,
 *           RegisterActiveObject / GetActiveObject, a file moniker's
 *           BindToObject, the child's entry once the child is dead.
 *
 *   cl /nologo /W3 /MT com1622.c
 *   com1622.exe > com1622.txt
 */
#define COBJMACROS
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <objbase.h>
#include <ole2.h>
#include <ctxtcall.h>
#include <oleauto.h>
#include <stdio.h>
#include <string.h>
#include <stdarg.h>
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")
#pragma comment(lib, "uuid.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "advapi32.lib")

static void hex(const void *p, size_t n) {
    const unsigned char *b = (const unsigned char *)p;
    size_t i;
    for (i = 0; i < n; i++) printf("%02x", b[i]);
}
static void pguid(const GUID *g) { hex(g, 16); }

static const GUID IID_ICustom1622 = {0x16221622, 0x1622, 0x1622, {0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xbb, 0x01}};
static const GUID IID_IAuto1622 = {0x16221622, 0x1622, 0x1622, {0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xbb, 0x02}};
static const GUID LIBID_1622 = {0x16221622, 0x1622, 0x1622, {0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xbb, 0x03}};
static const GUID IID_IClientSecurity_ = {0x0000013D, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_IMultiQI_ = {0x00000020, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_IRpcOptions_ = {0x00000144, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_ICallFactory_ = {0x1c733a30, 0x2a1c, 0x11ce, {0xad, 0xe5, 0x00, 0xaa, 0x00, 0x44, 0x77, 0x3d}};
static const GUID IID_IProxyManager_ = {0x00000008, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_IAgileObject_ = {0x94ea2b94, 0xe9cc, 0x49e0, {0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90}};
static const GUID IID_IStdMarshalInfo_ = {0x00000018, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_IExternalConnection_ = {0x00000019, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_INoMarshal_ = {0xecc8691b, 0xc1db, 0x4dc0, {0x85, 0x5e, 0x65, 0xf6, 0xc5, 0x51, 0xaf, 0x49}};

/* ------------------------------------------------------------- the object */

/* One object, five interfaces: IPersist (also its IUnknown), IDispatch,
 * IAuto1622 (the type library's), ICustom1622 (no marshaller). */
typedef struct Obj {
    void **persist;
    void **disp;
    void **autoi;
    void **custom;
    LONG refs;
    DWORD ran_on;
    int ran_apt;
    BSTR seen_bstr;
    void (*hook)(struct Obj *);
    GUID asked[32];
    LONG nasked;
} Obj;

#define FROM(face, p) ((Obj *)((char *)(p) - (size_t)&((Obj *)0)->face))

static DWORD owner_tid, caller_tid;

static void ran(Obj *o) {
    APTTYPE t = (APTTYPE)-1;
    APTTYPEQUALIFIER q;
    o->ran_on = GetCurrentThreadId();
    o->ran_apt = SUCCEEDED(CoGetApartmentType(&t, &q)) ? (int)t : -1;
}

static const char *who(DWORD tid) {
    return tid == 0 ? "none" : tid == owner_tid ? "owner" : tid == caller_tid ? "caller" : "other";
}
static const char *apt_name(int t) {
    switch (t) {
    case 0: return "sta";
    case 1: return "mta";
    case 2: return "na";
    case 3: return "mainsta";
    default: return "none";
    }
}

static HRESULT obj_qi(Obj *o, REFIID r, void **p) {
    LONG n = InterlockedIncrement(&o->nasked) - 1;
    if (n < 32) o->asked[n] = *r;
    *p = NULL;
    if (IsEqualGUID(r, &IID_IUnknown) || IsEqualGUID(r, &IID_IPersist)) *p = &o->persist;
    else if (IsEqualGUID(r, &IID_IDispatch)) *p = &o->disp;
    else if (IsEqualGUID(r, &IID_IAuto1622)) *p = &o->autoi;
    else if (IsEqualGUID(r, &IID_ICustom1622)) *p = &o->custom;
    if (!*p) return E_NOINTERFACE;
    InterlockedIncrement(&o->refs);
    return S_OK;
}

#define IUNK(face)                                                                                   \
    static HRESULT STDMETHODCALLTYPE face##_qi(void *t, REFIID r, void **p) { return obj_qi(FROM(face, t), r, p); } \
    static ULONG STDMETHODCALLTYPE face##_addref(void *t) { return InterlockedIncrement(&FROM(face, t)->refs); } \
    static ULONG STDMETHODCALLTYPE face##_release(void *t) { return InterlockedDecrement(&FROM(face, t)->refs); }
IUNK(persist)
IUNK(disp)
IUNK(autoi)
IUNK(custom)

static HRESULT STDMETHODCALLTYPE p_classid(void *t, CLSID *c) {
    Obj *o = FROM(persist, t);
    ran(o);
    if (o->hook) o->hook(o);
    *c = IID_ICustom1622;
    return S_OK;
}
static void *persist_vt[] = {(void *)persist_qi, (void *)persist_addref, (void *)persist_release, (void *)p_classid};

static HRESULT STDMETHODCALLTYPE d_count(void *t, UINT *n) {
    ran(FROM(disp, t));
    *n = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE d_info(void *t, UINT i, LCID l, ITypeInfo **ti) {
    ran(FROM(disp, t));
    *ti = NULL;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE d_ids(void *t, REFIID r, LPOLESTR *names, UINT n, LCID l, DISPID *ids) {
    UINT i;
    ran(FROM(disp, t));
    for (i = 0; i < n; i++) ids[i] = 7 + (DISPID)i;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE d_invoke(void *t, DISPID id, REFIID r, LCID l, WORD flags, DISPPARAMS *dp, VARIANT *res, EXCEPINFO *ei, UINT *bad) {
    Obj *o = FROM(disp, t);
    ran(o);
    o->seen_bstr = NULL;
    if (dp && dp->cArgs > 0 && V_VT(&dp->rgvarg[0]) == VT_BSTR) o->seen_bstr = V_BSTR(&dp->rgvarg[0]);
    if (res) {
        V_VT(res) = VT_I4;
        V_I4(res) = id * 1000 + (dp ? (LONG)dp->cArgs * 100 : 0) + (o->seen_bstr ? (LONG)SysStringLen(o->seen_bstr) : 0);
    }
    return S_OK;
}
static void *disp_vt[] = {(void *)disp_qi, (void *)disp_addref, (void *)disp_release, (void *)d_count, (void *)d_info, (void *)d_ids, (void *)d_invoke};

static HRESULT STDMETHODCALLTYPE a_ping(void *t, LONG a, LONG b, LONG *r) {
    ran(FROM(autoi, t));
    *r = a * 10 + b;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE a_mix(void *t, double d, LONG *r) {
    ran(FROM(autoi, t));
    *r = (LONG)(d * 4.0);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE a_self(void *t, IUnknown **out) {
    Obj *o = FROM(autoi, t);
    ran(o);
    *out = (IUnknown *)&o->persist;
    InterlockedIncrement(&o->refs);
    return S_OK;
}
static void *auto_vt[] = {(void *)autoi_qi, (void *)autoi_addref, (void *)autoi_release, (void *)a_ping, (void *)a_mix, (void *)a_self};

static HRESULT STDMETHODCALLTYPE c_poke(void *t) {
    ran(FROM(custom, t));
    return S_OK;
}
static void *custom_vt[] = {(void *)custom_qi, (void *)custom_addref, (void *)custom_release, (void *)c_poke};

static Obj *obj_new(void) {
    Obj *o = (Obj *)calloc(1, sizeof *o);
    o->persist = persist_vt;
    o->disp = disp_vt;
    o->autoi = auto_vt;
    o->custom = custom_vt;
    o->refs = 1;
    return o;
}

static void asked(Obj *o) {
    LONG i, n = o->nasked < 32 ? o->nasked : 32;
    printf(" asked=");
    for (i = 0; i < n; i++) {
        if (i) printf(",");
        pguid(&o->asked[i]);
    }
    o->nasked = 0;
}

/* ---------------------------------------------------------- apartments */

typedef struct Apt {
    DWORD kind;
    void (*job)(struct Apt *);
    DWORD delay;
    int peek;
    int leave; /* end at once after the job */
    int nopump; /* after the delay, end without looking for messages */
    Obj *obj;
    IStream *stream;
    HRESULT hr;
    LONG refs_after;
    DWORD cookie;
    HANDLE ready, quit, thread;
    DWORD tid;
} Apt;

static void pump_until_quit(Apt *a) {
    MSG m;
    int first = 1;
    while (GetMessageW(&m, NULL, 0, 0) > 0) {
        if (a->peek && first && m.hwnd) {
            char cls[64] = "", text[64] = "";
            DWORD before = a->obj ? a->obj->ran_on : 0;
            GetClassNameA(m.hwnd, cls, sizeof cls);
            GetWindowTextA(m.hwnd, text, sizeof text);
            printf("wait got class=%s text=%s msg=%04x thread=%s msgonly=%d ran-before-dispatch=%d", cls, text, m.message,
                   GetWindowThreadProcessId(m.hwnd, NULL) == GetCurrentThreadId() ? "own" : "other",
                   GetAncestor(m.hwnd, GA_PARENT) != GetDesktopWindow(), before != 0);
            DispatchMessageW(&m);
            printf(" ran-after-dispatch=%d\n", a->obj && a->obj->ran_on != 0);
            first = 0;
            continue;
        }
        DispatchMessageW(&m);
    }
}

static DWORD WINAPI apt_main(void *p) {
    Apt *a = (Apt *)p;
    MSG m;
    PeekMessageW(&m, NULL, 0, 0, PM_NOREMOVE);
    CoInitializeEx(NULL, a->kind);
    a->tid = GetCurrentThreadId();
    if (a->job) a->job(a);
    SetEvent(a->ready);
    if (!a->leave) {
        if (a->delay) Sleep(a->delay);
        if (a->nopump) {
        } else if (a->kind == COINIT_APARTMENTTHREADED) pump_until_quit(a);
        else WaitForSingleObject(a->quit, INFINITE);
    }
    CoUninitialize();
    return 0;
}

static void apt_start(Apt *a, DWORD kind, void (*job)(Apt *)) {
    a->kind = kind;
    a->job = job;
    a->ready = CreateEventW(NULL, TRUE, FALSE, NULL);
    a->quit = CreateEventW(NULL, TRUE, FALSE, NULL);
    a->thread = CreateThread(NULL, 0, apt_main, a, 0, NULL);
    WaitForSingleObject(a->ready, 10000);
    owner_tid = a->tid;
}

static void apt_stop(Apt *a) {
    if (a->kind == COINIT_APARTMENTTHREADED) PostThreadMessageW(a->tid, WM_QUIT, 0, 0);
    SetEvent(a->quit);
    WaitForSingleObject(a->thread, 10000);
    CloseHandle(a->thread);
    CloseHandle(a->ready);
    CloseHandle(a->quit);
}

/* Run `fn(arg)` in a new thread of apartment `kind` and wait for it
 * (`ms`; "hung" printed if it did not end). */
typedef struct Run {
    DWORD kind;
    void (*fn)(void *);
    void *arg;
} Run;
/* A Run's kind for a thread that joins no apartment (#1669). */
#define NOINIT 0xFFFFFFFFu
static DWORD WINAPI run_main(void *p) {
    Run *r = (Run *)p;
    if (r->kind != NOINIT) CoInitializeEx(NULL, r->kind);
    caller_tid = GetCurrentThreadId();
    r->fn(r->arg);
    if (r->kind != NOINIT) CoUninitialize();
    return 0;
}
static void run_in(DWORD kind, void (*fn)(void *), void *arg, DWORD ms) {
    Run r;
    HANDLE t;
    DWORD saved = caller_tid;
    r.kind = kind;
    r.fn = fn;
    r.arg = arg;
    t = CreateThread(NULL, 0, run_main, &r, 0, NULL);
    if (WaitForSingleObject(t, ms) != WAIT_OBJECT_0) printf(" hung\n");
    CloseHandle(t);
    caller_tid = saved;
}

/* ---------------------------------------------------------------- x */

static void job_marshal_persist(Apt *a) {
    a->obj = obj_new();
    a->hr = CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&a->obj->persist, &a->stream);
    a->refs_after = a->obj->refs;
}

static const char *rel(void *p, Obj *o, void *self) {
    if (p == (void *)(ULONG_PTR)0xAAAA) return "untouched";
    if (!p) return "null";
    if (p == self) return "self";
    if (p == &o->persist || p == &o->disp || p == &o->autoi || p == &o->custom) return "obj";
    return "other";
}

typedef struct XCase {
    const char *label;
    Apt *owner;
} XCase;

static void x_body(void *arg) {
    XCase *x = (XCase *)arg;
    Obj *o = x->owner->obj;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr;
    CLSID c;
    struct {
        const char *name;
        const GUID *iid;
    } qis[] = {
        {"unknown", &IID_IUnknown}, {"persist", &IID_IPersist}, {"dispatch", &IID_IDispatch}, {"custom", &IID_ICustom1622},
        {"stream", &IID_IStream}, {"marshal", &IID_IMarshal}, {"clientsecurity", &IID_IClientSecurity_}, {"multiqi", &IID_IMultiQI_},
        {"rpcoptions", &IID_IRpcOptions_}, {"callfactory", &IID_ICallFactory_}, {"proxymanager", &IID_IProxyManager_},
        {"agile", &IID_IAgileObject_}, {"stdmarshalinfo", &IID_IStdMarshalInfo_}, {"extconn", &IID_IExternalConnection_},
        {"nomarshal", &IID_INoMarshal_},
    };
    int i;
    printf("x %s marshal hr=%08lx refs=%ld", x->label, (unsigned long)x->owner->hr, x->owner->refs_after);
    asked(o);
    printf("\n");
    hr = CoGetInterfaceAndReleaseStream(x->owner->stream, &IID_IPersist, &p);
    printf("x %s unmarshal hr=%08lx p=%s refs=%ld", x->label, (unsigned long)hr, rel(p, o, NULL), o->refs);
    asked(o);
    printf("\n");
    if (FAILED(hr) || !p) return;
    o->ran_on = 0;
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf("x %s call hr=%08lx ran=%s apt=%s refs=%ld\n", x->label, (unsigned long)hr, who(o->ran_on), apt_name(o->ran_apt), o->refs);
    {
        ULONG a1 = IUnknown_AddRef((IUnknown *)p);
        ULONG a2 = IUnknown_AddRef((IUnknown *)p);
        ULONG r1 = IUnknown_Release((IUnknown *)p);
        ULONG r2 = IUnknown_Release((IUnknown *)p);
        printf("x %s counts addref=%lu,%lu release=%lu,%lu refs=%ld\n", x->label, a1, a2, r1, r2, o->refs);
    }
    for (i = 0; i < (int)(sizeof qis / sizeof qis[0]); i++) {
        void *q = (void *)(ULONG_PTR)0xAAAA;
        LONG before = o->refs;
        hr = IUnknown_QueryInterface((IUnknown *)p, qis[i].iid, &q);
        printf("x %s qi %s hr=%08lx p=%s refs=%+ld", x->label, qis[i].name, (unsigned long)hr, rel(q, o, p), o->refs - before);
        asked(o);
        printf("\n");
        if (SUCCEEDED(hr) && q) IUnknown_Release((IUnknown *)q);
    }
    {
        IUnknown *u1 = NULL, *u2 = NULL, *ud = NULL;
        IDispatch *d = NULL;
        IUnknown_QueryInterface((IUnknown *)p, &IID_IUnknown, (void **)&u1);
        IUnknown_QueryInterface((IUnknown *)p, &IID_IUnknown, (void **)&u2);
        hr = IUnknown_QueryInterface((IUnknown *)p, &IID_IDispatch, (void **)&d);
        if (d) IDispatch_QueryInterface(d, &IID_IUnknown, (void **)&ud);
        printf("x %s identity unk-twice=%d unk-of-dispatch=%d unk-is-p=%d\n", x->label, u1 == u2, u1 == ud, (void *)u1 == p);
        if (d) {
            UINT n = 99;
            DISPID id = -1;
            LPOLESTR name = L"Foo";
            VARIANT arg, res;
            DISPPARAMS dp;
            BSTR b = SysAllocString(L"abcd");
            o->ran_on = 0;
            hr = IDispatch_GetTypeInfoCount(d, &n);
            printf("x %s dispatch count hr=%08lx n=%u ran=%s", x->label, (unsigned long)hr, n, who(o->ran_on));
            o->ran_on = 0;
            hr = IDispatch_GetIDsOfNames(d, &IID_NULL, &name, 1, 0, &id);
            printf(" ids hr=%08lx id=%ld ran=%s", (unsigned long)hr, id, who(o->ran_on));
            VariantInit(&arg);
            VariantInit(&res);
            V_VT(&arg) = VT_BSTR;
            V_BSTR(&arg) = b;
            dp.rgvarg = &arg;
            dp.cArgs = 1;
            dp.rgdispidNamedArgs = NULL;
            dp.cNamedArgs = 0;
            o->ran_on = 0;
            hr = IDispatch_Invoke(d, 7, &IID_NULL, 0, DISPATCH_METHOD, &dp, &res, NULL, NULL);
            printf(" invoke hr=%08lx res=%u:%ld ran=%s bstr=%s\n", (unsigned long)hr, V_VT(&res), V_I4(&res), who(o->ran_on),
                   o->seen_bstr == b ? "same" : o->seen_bstr ? "copy" : "none");
            SysFreeString(b);
            IDispatch_Release(d);
        }
        if (u1) IUnknown_Release(u1);
        if (u2) IUnknown_Release(u2);
        if (ud) IUnknown_Release(ud);
    }
    printf("x %s before-release refs=%ld", x->label, o->refs);
    asked(o);
    printf("\n");
    {
        ULONG left = IUnknown_Release((IUnknown *)p);
        printf("x %s release left=%lu refs=%ld", x->label, left, o->refs);
        Sleep(100);
        printf(" refs-later=%ld\n", o->refs);
    }
}

static void x_case(const char *label, DWORD owner_kind, DWORD caller_kind) {
    Apt a;
    XCase x;
    memset(&a, 0, sizeof a);
    apt_start(&a, owner_kind, job_marshal_persist);
    x.label = label;
    x.owner = &a;
    run_in(caller_kind, x_body, &x, 20000);
    apt_stop(&a);
    printf("x %s end refs=%ld\n", label, a.obj->refs);
}

/* ---------------------------------------------------------------- wait */

static void wait_body(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = NULL;
    CLSID c;
    DWORD t0 = GetTickCount(), t1, t2;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    t1 = GetTickCount();
    printf("wait unmarshal hr=%08lx p=%s took=%s\n", (unsigned long)hr, rel(p, a->obj, NULL), t1 - t0 >= 400 ? "long" : "short");
    if (!p) return;
    a->obj->ran_on = 0;
    hr = IPersist_GetClassID((IPersist *)p, &c);
    t2 = GetTickCount();
    printf("wait call hr=%08lx ran=%s took=%s\n", (unsigned long)hr, who(a->obj->ran_on), t2 - t1 >= 400 ? "long" : "short");
    IUnknown_Release((IUnknown *)p);
}

static void wait_round(void) {
    DWORD kinds[2] = {COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED};
    int i;
    for (i = 0; i < 2; i++) {
        Apt a;
        memset(&a, 0, sizeof a);
        a.delay = 800;
        a.peek = 1;
        printf("wait caller=%s\n", i ? "sta" : "mta");
        apt_start(&a, COINIT_APARTMENTTHREADED, job_marshal_persist);
        run_in(kinds[i], wait_body, &a, 20000);
        apt_stop(&a);
    }
}

/* ---------------------------------------------------------------- pump */

static const char *pump_tag = "pump";
static HWND caller_hwnd;
static int got_sent, got_posted, got_preposted;
static LRESULT sent_result;
static BOOL sent_ok;
static IStream *cb_stream;
static Obj *cb_obj;
static HRESULT cb_hr;

static LRESULT CALLBACK pump_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_APP + 1) {
        got_sent = 1;
        return 0x1622;
    }
    if (m == WM_APP + 2) {
        got_posted = 1;
        return 0;
    }
    if (m == WM_APP + 3) {
        got_preposted = 1;
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static void hook_send(Obj *o) {
    DWORD_PTR r = 0;
    sent_ok = (BOOL)SendMessageTimeoutW(caller_hwnd, WM_APP + 1, 0, 0, SMTO_NORMAL, 3000, &r);
    sent_result = (LRESULT)r;
    PostMessageW(caller_hwnd, WM_APP + 2, 0, 0);
}

static void hook_callback(Obj *o) {
    void *q = NULL;
    CLSID c;
    cb_hr = CoGetInterfaceAndReleaseStream(cb_stream, &IID_IPersist, &q);
    if (q) {
        cb_obj->ran_on = 0;
        IPersist_GetClassID((IPersist *)q, &c);
        IUnknown_Release((IUnknown *)q);
    }
}

static void pump_body(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = NULL;
    CLSID c;
    HRESULT hr;
    MSG m;
    WNDCLASSW wc;
    APTTYPE t = (APTTYPE)-1;
    APTTYPEQUALIFIER q;
    CoGetApartmentType(&t, &q);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = pump_proc;
    wc.lpszClassName = L"Pump1622";
    RegisterClassW(&wc);
    caller_hwnd = CreateWindowW(L"Pump1622", L"", 0, 0, 0, 0, 0, NULL, NULL, NULL, NULL);
    hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    if (!p) {
        printf("%s %s unmarshal hr=%08lx\n", pump_tag, apt_name(t), (unsigned long)hr);
        return;
    }
    got_sent = got_posted = got_preposted = 0;
    sent_ok = 0;
    sent_result = 0;
    a->obj->hook = hook_send;
    PostMessageW(caller_hwnd, WM_APP + 3, 0, 0);
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf("%s %s messages hr=%08lx sent=%d sent-ok=%d sent-result=%lx posted=%d preposted=%d", pump_tag, apt_name(t), (unsigned long)hr, got_sent, sent_ok,
           (unsigned long)sent_result, got_posted, got_preposted);
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
    printf(" posted-later=%d preposted-later=%d\n", got_posted, got_preposted);

    /* A call back into this apartment from the object's. */
    cb_obj = obj_new();
    hr = CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&cb_obj->persist, &cb_stream);
    a->obj->hook = hook_callback;
    cb_hr = E_FAIL;
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf("%s %s callback hr=%08lx unmarshal=%08lx ran=%s apt=%s refs=%ld\n", pump_tag, apt_name(t), (unsigned long)hr, (unsigned long)cb_hr, who(cb_obj->ran_on),
           apt_name(cb_obj->ran_apt), cb_obj->refs);
    a->obj->hook = NULL;
    IUnknown_Release((IUnknown *)p);
    DestroyWindow(caller_hwnd);
    UnregisterClassW(L"Pump1622", NULL);
}

static void pump_round(void) {
    DWORD kinds[2] = {COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
    int i;
    for (i = 0; i < 2; i++) {
        Apt a;
        memset(&a, 0, sizeof a);
        apt_start(&a, COINIT_APARTMENTTHREADED, job_marshal_persist);
        run_in(kinds[i], pump_body, &a, 20000);
        apt_stop(&a);
    }
}

/* ---------------------------------------------------------------- dead */

static void dead_unmarshal(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    printf("dead gone-before unmarshal hr=%08lx p=%s\n", (unsigned long)hr, rel(p, a->obj, NULL));
    if (SUCCEEDED(hr) && p) {
        CLSID c;
        hr = IPersist_GetClassID((IPersist *)p, &c);
        printf("dead gone-before call hr=%08lx\n", (unsigned long)hr);
        IUnknown_Release((IUnknown *)p);
    }
}

static Apt *dead_apt;
static void dead_later(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = NULL;
    CLSID c;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    printf("dead gone-after unmarshal hr=%08lx p=%s", (unsigned long)hr, rel(p, a->obj, NULL));
    if (!p) {
        printf("\n");
        return;
    }
    apt_stop(a);
    printf(" refs-at-end=%ld", a->obj->refs);
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf(" call hr=%08lx", (unsigned long)hr);
    {
        void *q = NULL;
        hr = IUnknown_QueryInterface((IUnknown *)p, &IID_IDispatch, &q);
        printf(" qi hr=%08lx", (unsigned long)hr);
        if (q) IUnknown_Release((IUnknown *)q);
    }
    printf(" release=%lu\n", IUnknown_Release((IUnknown *)p));
}

static void dead_round(void) {
    Apt a;
    memset(&a, 0, sizeof a);
    a.leave = 1;
    apt_start(&a, COINIT_APARTMENTTHREADED, job_marshal_persist);
    WaitForSingleObject(a.thread, 10000);
    printf("dead gone-before refs=%ld\n", a.obj->refs);
    run_in(COINIT_MULTITHREADED, dead_unmarshal, &a, 10000);
    CloseHandle(a.thread);
    memset(&a, 0, sizeof a);
    apt_start(&a, COINIT_APARTMENTTHREADED, job_marshal_persist);
    run_in(COINIT_MULTITHREADED, dead_later, &a, 20000);
}

/* ---------------------------------------------------------------- git */

static IGlobalInterfaceTable *git_of(void) {
    IGlobalInterfaceTable *g = NULL;
    CoCreateInstance(&CLSID_StdGlobalInterfaceTable, NULL, CLSCTX_INPROC_SERVER, &IID_IGlobalInterfaceTable, (void **)&g);
    return g;
}

static IGlobalInterfaceTable *git_first;

static void job_git(Apt *a) {
    IGlobalInterfaceTable *g = git_of();
    void *p = NULL;
    HRESULT hr;
    DWORD bad = 0xAAAA;
    git_first = g;
    a->obj = obj_new();
    a->hr = IGlobalInterfaceTable_RegisterInterfaceInGlobal(g, (IUnknown *)&a->obj->persist, &IID_IPersist, &a->cookie);
    a->refs_after = a->obj->refs;
    printf("git register hr=%08lx cookie=%s refs=%ld", (unsigned long)a->hr, a->cookie ? "set" : "zero", a->refs_after);
    asked(a->obj);
    printf("\n");
    hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, a->cookie, &IID_IPersist, &p);
    printf("git same-apartment get hr=%08lx p=%s refs=%ld\n", (unsigned long)hr, rel(p, a->obj, NULL), a->obj->refs);
    if (p) IUnknown_Release((IUnknown *)p);
    hr = IGlobalInterfaceTable_RegisterInterfaceInGlobal(g, (IUnknown *)&a->obj->persist, &IID_ICustom1622, &bad);
    printf("git register-custom hr=%08lx cookie=%s refs=%ld\n", (unsigned long)hr, bad == 0xAAAA ? "untouched" : bad ? "set" : "zero", a->obj->refs);
    bad = 0xAAAA;
    hr = IGlobalInterfaceTable_RegisterInterfaceInGlobal(g, (IUnknown *)&a->obj->persist, &IID_IStream, &bad);
    printf("git register-lacking hr=%08lx cookie=%s\n", (unsigned long)hr, bad == 0xAAAA ? "untouched" : bad ? "set" : "zero");
    IGlobalInterfaceTable_Release(g);
}

static void git_body(void *arg) {
    Apt *a = (Apt *)arg;
    IGlobalInterfaceTable *g = git_of();
    void *p = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr;
    CLSID c;
    printf("git other same-object=%d\n", g == git_first);
    hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, a->cookie, &IID_IPersist, &p);
    printf("git other get hr=%08lx p=%s refs=%ld", (unsigned long)hr, rel(p, a->obj, NULL), a->obj->refs);
    if (SUCCEEDED(hr) && p) {
        a->obj->ran_on = 0;
        hr = IPersist_GetClassID((IPersist *)p, &c);
        printf(" call=%08lx ran=%s", (unsigned long)hr, who(a->obj->ran_on));
        IUnknown_Release((IUnknown *)p);
    }
    printf("\n");
    p = (void *)(ULONG_PTR)0xAAAA;
    hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, a->cookie, &IID_IDispatch, &p);
    printf("git other get-dispatch hr=%08lx p=%s\n", (unsigned long)hr, rel(p, a->obj, NULL));
    if (SUCCEEDED(hr) && p) IUnknown_Release((IUnknown *)p);
    p = (void *)(ULONG_PTR)0xAAAA;
    hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, a->cookie, &IID_ICustom1622, &p);
    printf("git other get-custom hr=%08lx p=%s\n", (unsigned long)hr, rel(p, a->obj, NULL));
    if (SUCCEEDED(hr) && p) IUnknown_Release((IUnknown *)p);
    p = (void *)(ULONG_PTR)0xAAAA;
    hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, 0x12345, &IID_IPersist, &p);
    printf("git other get-badcookie hr=%08lx p=%s\n", (unsigned long)hr, rel(p, a->obj, NULL));
    hr = IGlobalInterfaceTable_RevokeInterfaceFromGlobal(g, a->cookie);
    printf("git other revoke hr=%08lx refs=%ld\n", (unsigned long)hr, a->obj->refs);
    p = (void *)(ULONG_PTR)0xAAAA;
    hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, a->cookie, &IID_IPersist, &p);
    printf("git other get-revoked hr=%08lx p=%s\n", (unsigned long)hr, rel(p, a->obj, NULL));
    hr = IGlobalInterfaceTable_RevokeInterfaceFromGlobal(g, a->cookie);
    printf("git other revoke-again hr=%08lx\n", (unsigned long)hr);
    IGlobalInterfaceTable_Release(g);
}

static void git_round(void) {
    Apt a;
    memset(&a, 0, sizeof a);
    apt_start(&a, COINIT_APARTMENTTHREADED, job_git);
    caller_tid = GetCurrentThreadId();
    git_body(&a);
    apt_stop(&a);
    printf("git end refs=%ld\n", a.obj->refs);
}

/* ---------------------------------------------------------------- ctx */

static DWORD ctx_context;
static void job_ctx(Apt *a) {
    a->obj = obj_new();
    CreateStreamOnHGlobal(NULL, TRUE, &a->stream);
    a->hr = CoMarshalInterface(a->stream, &IID_IPersist, (IUnknown *)&a->obj->persist, ctx_context, NULL, MSHLFLAGS_NORMAL);
    a->refs_after = a->obj->refs;
    {
        LARGE_INTEGER zero = {0};
        IStream_Seek(a->stream, zero, STREAM_SEEK_SET, NULL);
    }
}

static void ctx_body(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    CLSID c;
    HRESULT hr = CoUnmarshalInterface(a->stream, &IID_IPersist, &p);
    printf("ctx %lu marshal=%08lx unmarshal hr=%08lx p=%s", ctx_context, (unsigned long)a->hr, (unsigned long)hr, rel(p, a->obj, NULL));
    if (SUCCEEDED(hr) && p) {
        a->obj->ran_on = 0;
        hr = IPersist_GetClassID((IPersist *)p, &c);
        printf(" call=%08lx ran=%s", (unsigned long)hr, who(a->obj->ran_on));
        IUnknown_Release((IUnknown *)p);
    }
    printf("\n");
    IStream_Release(a->stream);
}

static void ctx_round(void) {
    DWORD contexts[2] = {MSHCTX_LOCAL, MSHCTX_DIFFERENTMACHINE};
    int i;
    for (i = 0; i < 2; i++) {
        Apt a;
        memset(&a, 0, sizeof a);
        ctx_context = contexts[i];
        apt_start(&a, COINIT_APARTMENTTHREADED, job_ctx);
        run_in(COINIT_APARTMENTTHREADED, ctx_body, &a, 20000);
        apt_stop(&a);
    }
    {
        /* No marshaller: refused in the context too. */
        Obj *o = obj_new();
        IStream *s = NULL;
        HRESULT hr;
        CreateStreamOnHGlobal(NULL, TRUE, &s);
        hr = CoMarshalInterface(s, &IID_ICustom1622, (IUnknown *)&o->persist, MSHCTX_LOCAL, NULL, MSHLFLAGS_NORMAL);
        printf("ctx custom-local marshal hr=%08lx refs=%ld\n", (unsigned long)hr, o->refs);
        hr = CoMarshalInterface(s, &IID_ICustom1622, (IUnknown *)&o->persist, MSHCTX_INPROC, NULL, MSHLFLAGS_TABLESTRONG);
        printf("ctx custom-tablestrong marshal hr=%08lx refs=%ld\n", (unsigned long)hr, o->refs);
        hr = CoMarshalInterface(s, &IID_IAuto1622, (IUnknown *)&o->persist, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL);
        printf("ctx auto-unregistered marshal hr=%08lx refs=%ld\n", (unsigned long)hr, o->refs);
        IStream_Release(s);
    }
}

/* ---------------------------------------------------------------- tlb */

static WCHAR tlb_path[MAX_PATH];

static HRESULT add_func(ICreateTypeInfo *ti, UINT index, const WCHAR *name, UINT n, ELEMDESC *params, LPOLESTR *names) {
    FUNCDESC fd;
    HRESULT hr;
    memset(&fd, 0, sizeof fd);
    fd.memid = 0x60010000 + index;
    fd.funckind = FUNC_PUREVIRTUAL;
    fd.invkind = INVOKE_FUNC;
    fd.callconv = CC_STDCALL;
    fd.cParams = (SHORT)n;
    fd.lprgelemdescParam = params;
    fd.elemdescFunc.tdesc.vt = VT_HRESULT;
    hr = ICreateTypeInfo_AddFuncDesc(ti, index, &fd);
    if (FAILED(hr)) return hr;
    (void)name;
    return ICreateTypeInfo_SetFuncAndParamNames(ti, index, names, n + 1);
}

static HRESULT make_typelib(void) {
    ICreateTypeLib2 *lib = NULL;
    ICreateTypeInfo *ti = NULL;
    ITypeLib *std = NULL;
    ITypeInfo *unk = NULL;
    HREFTYPE href = 0;
    HRESULT hr;
    TYPEDESC i4 = {0}, unkd = {0};
    ELEMDESC ping[3], mix[2], self[1];
    LPOLESTR ping_names[] = {L"Ping", L"a", L"b", L"r"};
    LPOLESTR mix_names[] = {L"Mix", L"d", L"r"};
    LPOLESTR self_names[] = {L"Self", L"out"};
    WCHAR dir[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    swprintf(tlb_path, MAX_PATH, L"%slib1622-%u.tlb", dir, (unsigned)GetCurrentProcessId());
    hr = CreateTypeLib2(sizeof(void *) == 8 ? SYS_WIN64 : SYS_WIN32, tlb_path, &lib);
    if (FAILED(hr)) return hr;
    ICreateTypeLib2_SetGuid(lib, &LIBID_1622);
    ICreateTypeLib2_SetName(lib, L"Lib1622");
    ICreateTypeLib2_SetVersion(lib, 1, 0);
    ICreateTypeLib2_SetLcid(lib, LOCALE_NEUTRAL);
    hr = ICreateTypeLib2_CreateTypeInfo(lib, L"IAuto1622", TKIND_INTERFACE, &ti);
    if (FAILED(hr)) return hr;
    ICreateTypeInfo_SetGuid(ti, &IID_IAuto1622);
    ICreateTypeInfo_SetTypeFlags(ti, TYPEFLAG_FOLEAUTOMATION);
    hr = LoadRegTypeLib(&IID_StdOle, STDOLE2_MAJORVERNUM, STDOLE2_MINORVERNUM, STDOLE2_LCID, &std);
    if (FAILED(hr)) return hr;
    ITypeLib_GetTypeInfoOfGuid(std, &IID_IUnknown, &unk);
    ICreateTypeInfo_AddRefTypeInfo(ti, unk, &href);
    ICreateTypeInfo_AddImplType(ti, 0, href);
    i4.vt = VT_I4;
    unkd.vt = VT_UNKNOWN;
    memset(ping, 0, sizeof ping);
    memset(mix, 0, sizeof mix);
    memset(self, 0, sizeof self);
    ping[0].tdesc.vt = VT_I4;
    ping[0].paramdesc.wParamFlags = PARAMFLAG_FIN;
    ping[1] = ping[0];
    ping[2].tdesc.vt = VT_PTR;
    ping[2].tdesc.lptdesc = &i4;
    ping[2].paramdesc.wParamFlags = PARAMFLAG_FOUT | PARAMFLAG_FRETVAL;
    mix[0].tdesc.vt = VT_R8;
    mix[0].paramdesc.wParamFlags = PARAMFLAG_FIN;
    mix[1] = ping[2];
    self[0].tdesc.vt = VT_PTR;
    self[0].tdesc.lptdesc = &unkd;
    self[0].paramdesc.wParamFlags = PARAMFLAG_FOUT | PARAMFLAG_FRETVAL;
    hr = add_func(ti, 0, L"Ping", 3, ping, ping_names);
    if (SUCCEEDED(hr)) hr = add_func(ti, 1, L"Mix", 2, mix, mix_names);
    if (SUCCEEDED(hr)) hr = add_func(ti, 2, L"Self", 1, self, self_names);
    if (FAILED(hr)) return hr;
    hr = ICreateTypeInfo_LayOut(ti);
    if (FAILED(hr)) return hr;
    hr = ICreateTypeLib2_SaveAllChanges(lib);
    ICreateTypeInfo_Release(ti);
    ICreateTypeLib2_Release(lib);
    ITypeInfo_Release(unk);
    ITypeLib_Release(std);
    return hr;
}

static void job_marshal_auto(Apt *a) {
    a->obj = obj_new();
    a->hr = CoMarshalInterThreadInterfaceInStream(&IID_IAuto1622, (IUnknown *)&a->obj->persist, &a->stream);
    a->refs_after = a->obj->refs;
}

typedef HRESULT(STDMETHODCALLTYPE *Ping)(void *, LONG, LONG, LONG *);
typedef HRESULT(STDMETHODCALLTYPE *Mix)(void *, double, LONG *);
typedef HRESULT(STDMETHODCALLTYPE *Self)(void *, IUnknown **);

static void tlb_body(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    void **vt;
    LONG r = -1;
    IUnknown *u = NULL;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IAuto1622, &p);
    printf("tlb marshal hr=%08lx unmarshal hr=%08lx p=%s\n", (unsigned long)a->hr, (unsigned long)hr, rel(p, a->obj, NULL));
    if (FAILED(hr) || !p) return;
    vt = *(void ***)p;
    a->obj->ran_on = 0;
    hr = ((Ping)vt[3])(p, 3, 4, &r);
    printf("tlb ping hr=%08lx r=%ld ran=%s\n", (unsigned long)hr, r, who(a->obj->ran_on));
    a->obj->ran_on = 0;
    r = -1;
    hr = ((Mix)vt[4])(p, 2.5, &r);
    printf("tlb mix hr=%08lx r=%ld ran=%s\n", (unsigned long)hr, r, who(a->obj->ran_on));
    a->obj->ran_on = 0;
    hr = ((Self)vt[5])(p, &u);
    printf("tlb self hr=%08lx u=%s ran=%s", (unsigned long)hr, rel(u, a->obj, NULL), who(a->obj->ran_on));
    if (u) {
        IPersist *ps = NULL;
        CLSID c;
        IUnknown_QueryInterface(u, &IID_IPersist, (void **)&ps);
        if (ps) {
            a->obj->ran_on = 0;
            hr = IPersist_GetClassID(ps, &c);
            printf(" call=%08lx ran=%s", (unsigned long)hr, who(a->obj->ran_on));
            IPersist_Release(ps);
        }
        IUnknown_Release(u);
    }
    printf("\n");
    IUnknown_Release((IUnknown *)p);
}

static void tlb_round(void) {
    ITypeLib *tl = NULL;
    HRESULT hr = make_typelib();
    HKEY key;
    char path[200], value[100] = "";
    LONG size = sizeof value;
    printf("tlb make hr=%08lx\n", (unsigned long)hr);
    if (FAILED(hr)) return;
    hr = LoadTypeLibEx(tlb_path, REGKIND_NONE, &tl);
    printf("tlb load hr=%08lx\n", (unsigned long)hr);
    if (FAILED(hr)) return;
    {
        ITypeInfo *ti = NULL;
        if (SUCCEEDED(ITypeLib_GetTypeInfoOfGuid(tl, &IID_IAuto1622, &ti))) {
            UINT i;
            for (i = 0; i < 3; i++) {
                FUNCDESC *fd = NULL;
                if (SUCCEEDED(ITypeInfo_GetFuncDesc(ti, i, &fd))) {
                    printf("tlb func %u vft=%d params=%d\n", i, fd->oVft / (int)sizeof(void *), fd->cParams);
                    ITypeInfo_ReleaseFuncDesc(ti, fd);
                }
            }
            ITypeInfo_Release(ti);
        }
    }
    hr = RegisterTypeLibForUser(tl, tlb_path, NULL);
    printf("tlb register hr=%08lx", (unsigned long)hr);
    sprintf(path, "Software\\Classes\\Interface\\{16221622-1622-1622-1622-16221622BB02}\\ProxyStubClsid32");
    if (RegOpenKeyExA(HKEY_CURRENT_USER, path, 0, KEY_READ, &key) == 0) {
        RegQueryValueA(key, NULL, value, &size);
        RegCloseKey(key);
    }
    printf(" ps=%s\n", value);
    {
        Apt a;
        memset(&a, 0, sizeof a);
        apt_start(&a, COINIT_APARTMENTTHREADED, job_marshal_auto);
        run_in(COINIT_APARTMENTTHREADED, tlb_body, &a, 20000);
        apt_stop(&a);
        printf("tlb sta end refs=%ld\n", a.obj->refs);
        memset(&a, 0, sizeof a);
        apt_start(&a, COINIT_APARTMENTTHREADED, job_marshal_auto);
        run_in(COINIT_MULTITHREADED, tlb_body, &a, 20000);
        apt_stop(&a);
        printf("tlb mta end refs=%ld\n", a.obj->refs);
    }
    hr = UnRegisterTypeLibForUser(&LIBID_1622, 1, 0, LOCALE_NEUTRAL, sizeof(void *) == 8 ? SYS_WIN64 : SYS_WIN32);
    printf("tlb unregister hr=%08lx\n", (unsigned long)hr);
    ITypeLib_Release(tl);
    DeleteFileW(tlb_path);
}

/* ---------------------------------------------------------------- ps */

static void ps_round(void) {
    struct {
        const char *name;
        GUID iid;
    } list[] = {
        {"IUnknown", {0x00000000, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IClassFactory", {0x00000001, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IMarshal", {0x00000003, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IMalloc", {0x00000002, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IStorage", {0x0000000B, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IStream", {0x0000000C, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IBindCtx", {0x0000000E, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IMoniker", {0x0000000F, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IRunningObjectTable", {0x00000010, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumUnknown", {0x00000100, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumString", {0x00000101, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumMoniker", {0x00000102, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumFORMATETC", {0x00000103, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumOLEVERB", {0x00000104, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumSTATDATA", {0x00000105, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IPersistStream", {0x00000109, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IPersistStorage", {0x0000010A, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IPersistFile", {0x0000010B, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IPersist", {0x0000010C, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IDataObject", {0x0000010E, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IAdviseSink", {0x0000010F, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IOleObject", {0x00000112, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IOleWindow", {0x00000114, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IOleClientSite", {0x00000118, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IDropSource", {0x00000121, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IDropTarget", {0x00000122, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IClientSecurity", {0x0000013D, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IGlobalInterfaceTable", {0x00000146, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IDispatch", {0x00020400, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"ITypeInfo", {0x00020401, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"ITypeLib", {0x00020402, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IEnumVARIANT", {0x00020404, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}},
        {"IErrorInfo", {0x1CF2B120, 0x547D, 0x101B, {0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19}}},
        {"ISupportErrorInfo", {0xDF0B3D60, 0x548F, 0x101B, {0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19}}},
        {"IConnectionPointContainer", {0xB196B284, 0xBAB4, 0x101A, {0xB6, 0x9C, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07}}},
        {"IConnectionPoint", {0xB196B286, 0xBAB4, 0x101A, {0xB6, 0x9C, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07}}},
        {"IProvideClassInfo", {0xB196B283, 0xBAB4, 0x101A, {0xB6, 0x9C, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07}}},
        {"IServiceProvider", {0x6D5140C1, 0x7436, 0x11CE, {0x80, 0x34, 0x00, 0xAA, 0x00, 0x60, 0x09, 0xFA}}},
        {"IAgileObject", {0x94ea2b94, 0xe9cc, 0x49e0, {0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90}}},
        {"IInspectable", {0xAF86E2E0, 0xB12D, 0x4C6A, {0x9C, 0x5A, 0xD7, 0xAA, 0x65, 0x10, 0x1E, 0x90}}},
        {"IAgileReference", {0xC03F6A43, 0x65A4, 0x9818, {0x98, 0x7E, 0xE0, 0xB8, 0x10, 0xD2, 0xA6, 0xF2}}},
    };
    int i;
    for (i = 0; i < (int)(sizeof list / sizeof list[0]); i++) {
        CLSID c;
        HRESULT hr;
        memset(&c, 0xAA, sizeof c);
        hr = CoGetPSClsid(&list[i].iid, &c);
        printf("ps %s hr=%08lx clsid=", list[i].name, (unsigned long)hr);
        pguid(&c);
        printf("\n");
    }
    {
        CLSID c;
        HRESULT hr;
        memset(&c, 0xAA, sizeof c);
        hr = CoGetPSClsid(&IID_ICustom1622, &c);
        printf("ps custom hr=%08lx clsid=", (unsigned long)hr);
        pguid(&c);
        printf("\n");
        hr = CoGetPSClsid(&IID_ICustom1622, NULL);
        printf("ps custom-null hr=%08lx\n", (unsigned long)hr);
        hr = CoGetPSClsid(NULL, &c);
        printf("ps null-iid hr=%08lx\n", (unsigned long)hr);
    }
}

/* ---------------------------------------------------------------- arg */

static const GUID IID_IArgs1622 = {0x16221622, 0x1622, 0x1622, {0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xbb, 0x04}};
static const GUID LIBID_Args1622 = {0x16221622, 0x1622, 0x1622, {0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xbb, 0x05}};

/* The callee: IDispatch (its IUnknown) and IArgs1622. */
typedef struct Srv {
    void **disp;
    void **args;
    LONG refs;
    IUnknown *kept;
} Srv;
#define SRV(face, p) ((Srv *)((char *)(p) - (size_t)&((Srv *)0)->face))

/* What the caller passed, for the callee to compare, and what the callee
 * gave, for the caller. */
static const char *arg_label;
static Obj *arg_c;
static Srv *arg_srv;
static DISPPARAMS *arg_dp;
static VARIANT *arg_rgvarg, *arg_res;
static BSTR arg_b, arg_bs, *arg_pbs, arg_given_b;
static SAFEARRAY *arg_sa, *arg_given_sa;
static LONG *arg_pn;
static IUnknown **arg_out_u;
static BSTR *arg_out_b;
static Obj *arg_given_o;

static const char *same(const void *seen, const void *passed) { return !seen ? "null" : seen == passed ? "same" : "copy"; }

static HRESULT srv_qi(Srv *s, REFIID r, void **p) {
    *p = NULL;
    if (IsEqualGUID(r, &IID_IUnknown) || IsEqualGUID(r, &IID_IDispatch)) *p = &s->disp;
    else if (IsEqualGUID(r, &IID_IArgs1622)) *p = &s->args;
    if (!*p) return E_NOINTERFACE;
    InterlockedIncrement(&s->refs);
    return S_OK;
}
#define SRVUNK(face)                                                                                  \
    static HRESULT STDMETHODCALLTYPE s##face##_qi(void *t, REFIID r, void **p) { return srv_qi(SRV(face, t), r, p); } \
    static ULONG STDMETHODCALLTYPE s##face##_addref(void *t) { return InterlockedIncrement(&SRV(face, t)->refs); } \
    static ULONG STDMETHODCALLTYPE s##face##_release(void *t) { return InterlockedDecrement(&SRV(face, t)->refs); }
SRVUNK(disp)
SRVUNK(args)

/* IPersist::GetClassID of `u` (an interface of the caller's object): its
 * HRESULT and the thread it ran on. */
static const char *call_back(Obj *o, IUnknown *u, HRESULT *hr) {
    IPersist *ps = NULL;
    CLSID c;
    o->ran_on = 0;
    *hr = u ? IUnknown_QueryInterface(u, &IID_IPersist, (void **)&ps) : E_POINTER;
    if (ps) {
        *hr = IPersist_GetClassID(ps, &c);
        IPersist_Release(ps);
    }
    return who(o->ran_on);
}

static HRESULT STDMETHODCALLTYPE s_count(void *t, UINT *n) {
    *n = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE s_info(void *t, UINT i, LCID l, ITypeInfo **ti) {
    *ti = NULL;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE s_ids(void *t, REFIID r, LPOLESTR *names, UINT n, LCID l, DISPID *ids) {
    UINT i;
    for (i = 0; i < n; i++) ids[i] = 21;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE s_invoke(void *t, DISPID id, REFIID r, LCID l, WORD flags, DISPPARAMS *dp, VARIANT *res, EXCEPINFO *ei, UINT *bad) {
    Srv *s = SRV(disp, t);
    HRESULT hr = S_OK;
    const char *w;
    printf("arg %s invoke %ld dp=%s res=%s", arg_label, id, same(dp, arg_dp), same(res, arg_res));
    if (res) printf(":%x", V_VT(res));
    if (id == 21 && dp && dp->cArgs == 7) {
        VARIANT *v = dp->rgvarg;
        IUnknown *u0 = NULL, *u1 = NULL;
        LONG sum = 0, i, before;
        printf(" n=%u rgvarg=%s vt=", dp->cArgs, same(v, arg_rgvarg));
        for (i = 0; i < 7; i++) printf("%s%x", i ? "," : "", V_VT(&v[i]));
        printf(" unk=%s disp=%s", rel(V_UNKNOWN(&v[0]), arg_c, NULL), rel(V_DISPATCH(&v[1]), arg_c, NULL));
        if (V_VT(&v[0]) == VT_UNKNOWN && V_UNKNOWN(&v[0])) IUnknown_QueryInterface(V_UNKNOWN(&v[0]), &IID_IUnknown, (void **)&u0);
        if (V_VT(&v[1]) == VT_DISPATCH && V_DISPATCH(&v[1])) IDispatch_QueryInterface(V_DISPATCH(&v[1]), &IID_IUnknown, (void **)&u1);
        printf(" ident=%d unk-is-v0=%d", u0 && u0 == u1, u0 && (void *)u0 == (void *)V_UNKNOWN(&v[0]));
        if (u0) IUnknown_Release(u0);
        if (u1) IUnknown_Release(u1);
        w = call_back(arg_c, V_UNKNOWN(&v[0]), &hr);
        printf(" call=%08lx ran=%s", (unsigned long)hr, w);
        before = arg_c->refs;
        s->kept = V_UNKNOWN(&v[0]);
        {
            ULONG count = IUnknown_AddRef(s->kept);
            printf(" keep-addref=%lu keep-refs=%+ld", count, arg_c->refs - before);
        }
        printf(" bstr=%s:%u", same(V_BSTR(&v[2]), arg_b), V_VT(&v[2]) == VT_BSTR ? SysStringLen(V_BSTR(&v[2])) : 0);
        if (V_VT(&v[3]) == (VT_ARRAY | VT_I4) && V_ARRAY(&v[3])) {
            SAFEARRAY *sa = V_ARRAY(&v[3]);
            LONG *data;
            VARTYPE vt = 0;
            SafeArrayGetVartype(sa, &vt);
            if (SUCCEEDED(SafeArrayAccessData(sa, (void **)&data))) {
                for (i = 0; i < (LONG)sa->rgsabound[0].cElements; i++) sum += data[i];
                SafeArrayUnaccessData(sa);
            }
            printf(" sa=%s:%lu:%ld:%x:%x", same(sa, arg_sa), sa->rgsabound[0].cElements, sum, vt, sa->fFeatures);
        }
        if (V_VT(&v[4]) == (VT_BYREF | VT_I4)) {
            printf(" byref=%s:%ld", same(V_I4REF(&v[4]), arg_pn), *V_I4REF(&v[4]));
            *V_I4REF(&v[4]) = 77;
        }
        printf(" i4=%ld", V_I4(&v[5]));
        if (V_VT(&v[6]) == (VT_BYREF | VT_BSTR)) {
            BSTR *pb = V_BSTRREF(&v[6]);
            printf(" bstrref=%s:%s", same(pb, arg_pbs), same(*pb, arg_bs));
            SysFreeString(*pb);
            *pb = arg_given_b = SysAllocString(L"pqrst");
        }
        if (res) {
            V_VT(res) = VT_DISPATCH;
            V_DISPATCH(res) = (IDispatch *)&s->disp;
            InterlockedIncrement(&s->refs);
        }
    } else if (id == 22) {
        w = call_back(arg_c, s->kept, &hr);
        printf(" call=%08lx ran=%s", (unsigned long)hr, w);
        if (res && s->kept) {
            V_VT(res) = VT_UNKNOWN;
            V_UNKNOWN(res) = s->kept;
            IUnknown_AddRef(s->kept);
        }
    } else if (id == 23) {
        if (s->kept) printf(" left=%lu", IUnknown_Release(s->kept));
        s->kept = NULL;
    } else if (id == 24 && res) {
        V_VT(res) = VT_BSTR;
        V_BSTR(res) = arg_given_b = SysAllocString(L"hello");
    } else if (id == 25 && res) {
        LONG k, *data;
        arg_given_sa = SafeArrayCreateVector(VT_I4, 0, 4);
        SafeArrayAccessData(arg_given_sa, (void **)&data);
        for (k = 0; k < 4; k++) data[k] = k + 1;
        SafeArrayUnaccessData(arg_given_sa);
        V_VT(res) = VT_ARRAY | VT_I4;
        V_ARRAY(res) = arg_given_sa;
    } else if (id == 26 && res) {
        arg_given_o = obj_new();
        V_VT(res) = VT_UNKNOWN;
        V_UNKNOWN(res) = (IUnknown *)&arg_given_o->persist;
    }
    printf("\n");
    return S_OK;
}
static void *srv_disp_vt[] = {(void *)sdisp_qi, (void *)sdisp_addref, (void *)sdisp_release, (void *)s_count, (void *)s_info, (void *)s_ids, (void *)s_invoke};

static HRESULT STDMETHODCALLTYPE a_take(void *t, IUnknown *u, BSTR b, VARIANT v, SAFEARRAY *sa, LONG *n) {
    HRESULT hr;
    const char *w;
    printf("arg %s take-seen u=%s", arg_label, rel(u, arg_c, NULL));
    w = call_back(arg_c, u, &hr);
    printf(" call=%08lx ran=%s bstr=%s:%u v=%x:%s sa=%s n=%s:%ld\n", (unsigned long)hr, w, same(b, arg_b), b ? SysStringLen(b) : 0, V_VT(&v),
           V_VT(&v) == VT_UNKNOWN ? rel(V_UNKNOWN(&v), arg_c, NULL) : "-", same(sa, arg_sa), same(n, arg_pn), n ? *n : -1);
    if (n) *n = 55;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE a_give(void *t, IUnknown **u, BSTR *b, VARIANT *v, LONG *r) {
    printf("arg %s give-seen u=%s:%s b=%s:%s v=%s:%x r=%s\n", arg_label, same(u, arg_out_u), u && *u ? "set" : "null", same(b, arg_out_b), b && *b ? "set" : "null",
           same(v, arg_res), v ? V_VT(v) : 0xFFFF, same(r, arg_pn));
    arg_given_o = obj_new();
    *u = (IUnknown *)&arg_given_o->persist;
    *b = arg_given_b = SysAllocString(L"given");
    V_VT(v) = VT_BSTR;
    V_BSTR(v) = SysAllocString(L"vv");
    *r = 3;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE a_back(void *t, IUnknown *u, IUnknown **r) {
    *r = u;
    if (u) IUnknown_AddRef(u);
    return S_OK;
}
static void *srv_args_vt[] = {(void *)sargs_qi, (void *)sargs_addref, (void *)sargs_release, (void *)a_take, (void *)a_give, (void *)a_back};

typedef HRESULT(STDMETHODCALLTYPE *Take)(void *, IUnknown *, BSTR, VARIANT, SAFEARRAY *, LONG *);
typedef HRESULT(STDMETHODCALLTYPE *Give)(void *, IUnknown **, BSTR *, VARIANT *, LONG *);
typedef HRESULT(STDMETHODCALLTYPE *Back)(void *, IUnknown *, IUnknown **);

static WCHAR args_tlb_path[MAX_PATH];

static HRESULT make_args_typelib(void) {
    ICreateTypeLib2 *lib = NULL;
    ICreateTypeInfo *ti = NULL;
    ITypeLib *std = NULL;
    ITypeInfo *unk = NULL;
    HREFTYPE href = 0;
    HRESULT hr;
    TYPEDESC i4 = {0}, unkd = {0}, bstrd = {0}, vard = {0};
    ELEMDESC take[5], give[4], back[2];
    LPOLESTR take_names[] = {L"Take", L"u", L"b", L"v", L"sa", L"n"};
    LPOLESTR give_names[] = {L"Give", L"u", L"b", L"v", L"r"};
    LPOLESTR back_names[] = {L"Back", L"u", L"r"};
    WCHAR dir[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    swprintf(args_tlb_path, MAX_PATH, L"%sargs1622-%u.tlb", dir, (unsigned)GetCurrentProcessId());
    hr = CreateTypeLib2(sizeof(void *) == 8 ? SYS_WIN64 : SYS_WIN32, args_tlb_path, &lib);
    if (FAILED(hr)) return hr;
    ICreateTypeLib2_SetGuid(lib, &LIBID_Args1622);
    ICreateTypeLib2_SetName(lib, L"Args1622");
    ICreateTypeLib2_SetVersion(lib, 1, 0);
    ICreateTypeLib2_SetLcid(lib, LOCALE_NEUTRAL);
    hr = ICreateTypeLib2_CreateTypeInfo(lib, L"IArgs1622", TKIND_INTERFACE, &ti);
    if (FAILED(hr)) return hr;
    ICreateTypeInfo_SetGuid(ti, &IID_IArgs1622);
    ICreateTypeInfo_SetTypeFlags(ti, TYPEFLAG_FOLEAUTOMATION);
    hr = LoadRegTypeLib(&IID_StdOle, STDOLE2_MAJORVERNUM, STDOLE2_MINORVERNUM, STDOLE2_LCID, &std);
    if (FAILED(hr)) return hr;
    ITypeLib_GetTypeInfoOfGuid(std, &IID_IUnknown, &unk);
    ICreateTypeInfo_AddRefTypeInfo(ti, unk, &href);
    ICreateTypeInfo_AddImplType(ti, 0, href);
    i4.vt = VT_I4;
    unkd.vt = VT_UNKNOWN;
    bstrd.vt = VT_BSTR;
    vard.vt = VT_VARIANT;
    memset(take, 0, sizeof take);
    memset(give, 0, sizeof give);
    memset(back, 0, sizeof back);
    take[0].tdesc.vt = VT_UNKNOWN;
    take[0].paramdesc.wParamFlags = PARAMFLAG_FIN;
    take[1].tdesc.vt = VT_BSTR;
    take[1].paramdesc.wParamFlags = PARAMFLAG_FIN;
    take[2].tdesc.vt = VT_VARIANT;
    take[2].paramdesc.wParamFlags = PARAMFLAG_FIN;
    take[3].tdesc.vt = VT_SAFEARRAY;
    take[3].tdesc.lptdesc = &i4;
    take[3].paramdesc.wParamFlags = PARAMFLAG_FIN;
    take[4].tdesc.vt = VT_PTR;
    take[4].tdesc.lptdesc = &i4;
    take[4].paramdesc.wParamFlags = PARAMFLAG_FIN | PARAMFLAG_FOUT;
    give[0].tdesc.vt = VT_PTR;
    give[0].tdesc.lptdesc = &unkd;
    give[0].paramdesc.wParamFlags = PARAMFLAG_FOUT;
    give[1].tdesc.vt = VT_PTR;
    give[1].tdesc.lptdesc = &bstrd;
    give[1].paramdesc.wParamFlags = PARAMFLAG_FOUT;
    give[2].tdesc.vt = VT_PTR;
    give[2].tdesc.lptdesc = &vard;
    give[2].paramdesc.wParamFlags = PARAMFLAG_FOUT;
    give[3].tdesc.vt = VT_PTR;
    give[3].tdesc.lptdesc = &i4;
    give[3].paramdesc.wParamFlags = PARAMFLAG_FOUT | PARAMFLAG_FRETVAL;
    back[0].tdesc.vt = VT_UNKNOWN;
    back[0].paramdesc.wParamFlags = PARAMFLAG_FIN;
    back[1].tdesc.vt = VT_PTR;
    back[1].tdesc.lptdesc = &unkd;
    back[1].paramdesc.wParamFlags = PARAMFLAG_FOUT | PARAMFLAG_FRETVAL;
    hr = add_func(ti, 0, L"Take", 5, take, take_names);
    if (SUCCEEDED(hr)) hr = add_func(ti, 1, L"Give", 4, give, give_names);
    if (SUCCEEDED(hr)) hr = add_func(ti, 2, L"Back", 2, back, back_names);
    if (FAILED(hr)) return hr;
    hr = ICreateTypeInfo_LayOut(ti);
    if (FAILED(hr)) return hr;
    hr = ICreateTypeLib2_SaveAllChanges(lib);
    ICreateTypeInfo_Release(ti);
    ICreateTypeLib2_Release(lib);
    ITypeInfo_Release(unk);
    ITypeLib_Release(std);
    return hr;
}

static void job_marshal_srv(Apt *a) {
    arg_srv = (Srv *)calloc(1, sizeof *arg_srv);
    arg_srv->disp = srv_disp_vt;
    arg_srv->args = srv_args_vt;
    arg_srv->refs = 1;
    a->hr = CoMarshalInterThreadInterfaceInStream(&IID_IDispatch, (IUnknown *)&arg_srv->disp, &a->stream);
}

static void arg_invoke(IDispatch *d, DISPID id, VARIANT *res) {
    DISPPARAMS none = {NULL, NULL, 0, 0};
    arg_dp = &none;
    VariantInit(res);
    arg_res = res;
    printf("arg %s call %ld hr=%08lx", arg_label, id, (unsigned long)IDispatch_Invoke(d, id, &IID_NULL, 0, DISPATCH_METHOD, &none, res, NULL, NULL));
}

static void arg_body(void *arg) {
    Apt *a = (Apt *)arg;
    IDispatch *d = NULL;
    void *pa = NULL;
    VARIANT v[7], res;
    DISPPARAMS dp;
    LONG n = 5, before, i;
    BSTR bs;
    SAFEARRAY *sa;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IDispatch, (void **)&d);
    printf("arg %s unmarshal hr=%08lx\n", arg_label, (unsigned long)hr);
    if (FAILED(hr) || !d) return;
    arg_c = obj_new();
    arg_b = SysAllocString(L"abcd");
    arg_bs = bs = SysAllocString(L"xy");
    sa = arg_sa = SafeArrayCreateVector(VT_I4, 0, 3);
    {
        LONG *data;
        SafeArrayAccessData(sa, (void **)&data);
        data[0] = 1;
        data[1] = 2;
        data[2] = 3;
        SafeArrayUnaccessData(sa);
    }
    for (i = 0; i < 7; i++) VariantInit(&v[i]);
    V_VT(&v[0]) = VT_UNKNOWN;
    V_UNKNOWN(&v[0]) = (IUnknown *)&arg_c->persist;
    V_VT(&v[1]) = VT_DISPATCH;
    V_DISPATCH(&v[1]) = (IDispatch *)&arg_c->disp;
    V_VT(&v[2]) = VT_BSTR;
    V_BSTR(&v[2]) = arg_b;
    V_VT(&v[3]) = VT_ARRAY | VT_I4;
    V_ARRAY(&v[3]) = sa;
    V_VT(&v[4]) = VT_BYREF | VT_I4;
    V_I4REF(&v[4]) = arg_pn = &n;
    V_VT(&v[5]) = VT_I4;
    V_I4(&v[5]) = 9;
    V_VT(&v[6]) = VT_BYREF | VT_BSTR;
    V_BSTRREF(&v[6]) = arg_pbs = &bs;
    dp.rgvarg = arg_rgvarg = v;
    dp.cArgs = 7;
    dp.rgdispidNamedArgs = NULL;
    dp.cNamedArgs = 0;
    arg_dp = &dp;
    VariantInit(&res);
    arg_res = &res;
    before = arg_c->refs;
    hr = IDispatch_Invoke(d, 21, &IID_NULL, 0, DISPATCH_METHOD, &dp, &res, NULL, NULL);
    printf("arg %s in hr=%08lx n=%ld bs=%s:%u res=%x:%s refs=%+ld v0=%x:%s v2=%s v3=%s\n", arg_label, (unsigned long)hr, n, same(bs, arg_given_b), bs ? SysStringLen(bs) : 0,
           V_VT(&res), V_VT(&res) == VT_DISPATCH ? rel(V_DISPATCH(&res), arg_c, d) : "-", arg_c->refs - before, V_VT(&v[0]), rel(V_UNKNOWN(&v[0]), arg_c, NULL),
           same(V_BSTR(&v[2]), arg_b), same(V_ARRAY(&v[3]), sa));
    VariantClear(&res);
    arg_invoke(d, 22, &res);
    printf(" res=%x:%s refs=%+ld\n", V_VT(&res), V_VT(&res) == VT_UNKNOWN ? rel(V_UNKNOWN(&res), arg_c, NULL) : "-", arg_c->refs - before);
    VariantClear(&res);
    arg_invoke(d, 23, &res);
    Sleep(100);
    printf(" refs=%+ld\n", arg_c->refs - before);
    arg_invoke(d, 24, &res);
    printf(" res=%x:%s:%u\n", V_VT(&res), V_VT(&res) == VT_BSTR ? same(V_BSTR(&res), arg_given_b) : "-", V_VT(&res) == VT_BSTR ? SysStringLen(V_BSTR(&res)) : 0);
    VariantClear(&res);
    arg_invoke(d, 25, &res);
    if (V_VT(&res) == (VT_ARRAY | VT_I4) && V_ARRAY(&res)) {
        LONG *data, sum = 0;
        SAFEARRAY *got = V_ARRAY(&res);
        if (SUCCEEDED(SafeArrayAccessData(got, (void **)&data))) {
            for (i = 0; i < (LONG)got->rgsabound[0].cElements; i++) sum += data[i];
            SafeArrayUnaccessData(got);
        }
        printf(" res=%x:%s:%lu:%ld", V_VT(&res), same(got, arg_given_sa), got->rgsabound[0].cElements, sum);
    }
    printf("\n");
    VariantClear(&res);
    arg_invoke(d, 26, &res);
    if (V_VT(&res) == VT_UNKNOWN && V_UNKNOWN(&res)) {
        HRESULT call;
        const char *w = call_back(arg_given_o, V_UNKNOWN(&res), &call);
        printf(" res=%x:%s call=%08lx ran=%s", V_VT(&res), rel(V_UNKNOWN(&res), arg_given_o, NULL), (unsigned long)call, w);
    }
    printf("\n");
    VariantClear(&res);
    hr = IDispatch_QueryInterface(d, &IID_IArgs1622, &pa);
    printf("arg %s args qi hr=%08lx p=%s\n", arg_label, (unsigned long)hr, pa ? "set" : "null");
    if (pa) {
        void **vt = *(void ***)pa;
        VARIANT vv, ov;
        LONG m = 5, r = -1;
        IUnknown *u = NULL, *back = NULL;
        BSTR b = NULL;
        VariantInit(&vv);
        V_VT(&vv) = VT_UNKNOWN;
        V_UNKNOWN(&vv) = (IUnknown *)&arg_c->persist;
        arg_pn = &m;
        before = arg_c->refs;
        hr = ((Take)vt[3])(pa, (IUnknown *)&arg_c->persist, arg_b, vv, sa, &m);
        printf("arg %s take hr=%08lx n=%ld refs=%+ld\n", arg_label, (unsigned long)hr, m, arg_c->refs - before);
        arg_out_u = &u;
        arg_out_b = &b;
        VariantInit(&ov);
        arg_res = &ov;
        arg_pn = &r;
        hr = ((Give)vt[4])(pa, &u, &b, &ov, &r);
        printf("arg %s give hr=%08lx u=%s b=%s:%u v=%x r=%ld", arg_label, (unsigned long)hr, rel(u, arg_given_o, NULL), same(b, arg_given_b), b ? SysStringLen(b) : 0,
               V_VT(&ov), r);
        if (u) {
            HRESULT call;
            const char *w = call_back(arg_given_o, u, &call);
            printf(" call=%08lx ran=%s", (unsigned long)call, w);
            IUnknown_Release(u);
        }
        printf("\n");
        SysFreeString(b);
        VariantClear(&ov);
        hr = ((Back)vt[5])(pa, (IUnknown *)&arg_c->persist, &back);
        printf("arg %s back hr=%08lx u=%s refs=%+ld\n", arg_label, (unsigned long)hr, rel(back, arg_c, NULL), arg_c->refs - before);
        if (back) IUnknown_Release(back);
        IUnknown_Release((IUnknown *)pa);
    }
    printf("arg %s release left=%lu", arg_label, IDispatch_Release(d));
    Sleep(100);
    printf(" refs=%ld\n", arg_c->refs);
    SysFreeString(arg_b);
    SysFreeString(bs);
    SafeArrayDestroy(sa);
}

static void arg_case(const char *label, DWORD owner_kind, DWORD caller_kind) {
    Apt a;
    memset(&a, 0, sizeof a);
    apt_start(&a, owner_kind, job_marshal_srv);
    arg_label = label;
    printf("arg %s marshal hr=%08lx\n", label, (unsigned long)a.hr);
    run_in(caller_kind, arg_body, &a, 20000);
    apt_stop(&a);
    printf("arg %s end srv-refs=%ld\n", label, arg_srv->refs);
}

static void arg_round(void) {
    ITypeLib *tl = NULL;
    HRESULT hr = make_args_typelib();
    printf("arg make hr=%08lx", (unsigned long)hr);
    if (SUCCEEDED(hr)) hr = LoadTypeLibEx(args_tlb_path, REGKIND_NONE, &tl);
    if (SUCCEEDED(hr)) hr = RegisterTypeLibForUser(tl, args_tlb_path, NULL);
    printf(" register hr=%08lx\n", (unsigned long)hr);
    arg_case("sta-sta", COINIT_APARTMENTTHREADED, COINIT_APARTMENTTHREADED);
    arg_case("sta-mta", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED);
    if (tl) {
        UnRegisterTypeLibForUser(&LIBID_Args1622, 1, 0, LOCALE_NEUTRAL, sizeof(void *) == 8 ? SYS_WIN64 : SYS_WIN32);
        ITypeLib_Release(tl);
    }
    DeleteFileW(args_tlb_path);
}

/* ---------------------------------------------------------------- sec */

static void sec_blanket(const char *what, IUnknown *p) {
    DWORD authn = 0xAAAA, authz = 0xAAAA, level = 0xAAAA, imp = 0xAAAA, caps = 0xAAAA;
    OLECHAR *principal = (OLECHAR *)(ULONG_PTR)0xAAAA;
    RPC_AUTH_IDENTITY_HANDLE info = (RPC_AUTH_IDENTITY_HANDLE)(ULONG_PTR)0xAAAA;
    HRESULT hr = CoQueryProxyBlanket(p, &authn, &authz, &principal, &level, &imp, &info, &caps);
    printf(" %s=%08lx:%lx:%lx:%s:%lx:%lx:%s:%lx", what, (unsigned long)hr, authn, authz,
           principal == (OLECHAR *)(ULONG_PTR)0xAAAA ? "untouched" : principal ? "set" : "null", level, imp,
           info == (RPC_AUTH_IDENTITY_HANDLE)(ULONG_PTR)0xAAAA ? "untouched" : info ? "set" : "null", caps);
    if (SUCCEEDED(hr) && principal && principal != (OLECHAR *)(ULONG_PTR)0xAAAA) CoTaskMemFree(principal);
}

static void cs_blanket(const char *what, IClientSecurity *cs, IUnknown *p) {
    DWORD authn = 0xAAAA, authz = 0xAAAA, level = 0xAAAA, imp = 0xAAAA, caps = 0xAAAA;
    OLECHAR *principal = (OLECHAR *)(ULONG_PTR)0xAAAA;
    void *info = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr = IClientSecurity_QueryBlanket(cs, p, &authn, &authz, &principal, &level, &imp, &info, &caps);
    printf(" %s=%08lx:%lx:%lx:%s:%lx:%lx:%s:%lx", what, (unsigned long)hr, authn, authz,
           principal == (OLECHAR *)(ULONG_PTR)0xAAAA ? "untouched" : principal ? "set" : "null", level, imp,
           info == (void *)(ULONG_PTR)0xAAAA ? "untouched" : info ? "set" : "null", caps);
    if (SUCCEEDED(hr) && principal && principal != (OLECHAR *)(ULONG_PTR)0xAAAA) CoTaskMemFree(principal);
}

static void sec_body(void *arg) {
    XCase *x = (XCase *)arg;
    Obj *o = x->owner->obj, *mine = obj_new();
    IUnknown *p = NULL, *u1 = NULL, *u2 = NULL, *q = NULL, *copy = NULL;
    IClientSecurity *cs = NULL, *cs2 = NULL;
    IUnknown *mq = NULL, *ro = NULL, *cf = NULL, *m = NULL, *pm = NULL;
    CLSID c;
    HRESULT hr = CoGetInterfaceAndReleaseStream(x->owner->stream, &IID_IPersist, (void **)&p);
    printf("sec %s unmarshal hr=%08lx p=%s\n", x->label, (unsigned long)hr, rel(p, o, NULL));
    if (!p) return;
    printf("sec %s query", x->label);
    sec_blanket("p", p);
    printf("\n");
    hr = CoSetProxyBlanket(p, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, NULL, EOAC_NONE);
    printf("sec %s set-winnt hr=%08lx", x->label, (unsigned long)hr);
    sec_blanket("then", p);
    printf("\n");
    hr = CoSetProxyBlanket(p, RPC_C_AUTHN_DEFAULT, RPC_C_AUTHZ_DEFAULT, COLE_DEFAULT_PRINCIPAL, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_DEFAULT, COLE_DEFAULT_AUTHINFO,
                           EOAC_DEFAULT);
    printf("sec %s set-default hr=%08lx", x->label, (unsigned long)hr);
    sec_blanket("then", p);
    printf("\n");
    hr = CoSetProxyBlanket(p, RPC_C_AUTHN_NONE, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_NONE, RPC_C_IMP_LEVEL_IDENTIFY, NULL, EOAC_NONE);
    printf("sec %s set-none hr=%08lx", x->label, (unsigned long)hr);
    sec_blanket("then", p);
    o->ran_on = 0;
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf(" call=%08lx ran=%s\n", (unsigned long)hr, who(o->ran_on));
    hr = CoSetProxyBlanket(p, 0x1234, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, NULL, EOAC_NONE);
    printf("sec %s set-badauthn hr=%08lx", x->label, (unsigned long)hr);
    hr = CoSetProxyBlanket(p, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, 9, RPC_C_IMP_LEVEL_IMPERSONATE, NULL, EOAC_NONE);
    printf(" badlevel=%08lx", (unsigned long)hr);
    hr = CoSetProxyBlanket(p, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, 9, NULL, EOAC_NONE);
    printf(" badimp=%08lx\n", (unsigned long)hr);
    /* Not a proxy: an object of this apartment, NULL. */
    hr = CoSetProxyBlanket((IUnknown *)&mine->persist, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, NULL, EOAC_NONE);
    printf("sec %s object set=%08lx", x->label, (unsigned long)hr);
    sec_blanket("query", (IUnknown *)&mine->persist);
    copy = (IUnknown *)(ULONG_PTR)0xAAAA;
    hr = CoCopyProxy((IUnknown *)&mine->persist, &copy);
    printf(" copy=%08lx:%s refs=%ld", (unsigned long)hr, rel(copy, mine, NULL), mine->refs);
    asked(mine);
    printf("\n");
    hr = CoSetProxyBlanket(NULL, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, NULL, EOAC_NONE);
    printf("sec %s null set=%08lx", x->label, (unsigned long)hr);
    sec_blanket("query", NULL);
    copy = (IUnknown *)(ULONG_PTR)0xAAAA;
    hr = CoCopyProxy(NULL, &copy);
    printf(" copy=%08lx:%s", (unsigned long)hr, rel(copy, mine, NULL));
    hr = CoCopyProxy(p, NULL);
    printf(" copy-null-out=%08lx\n", (unsigned long)hr);
    /* CoCopyProxy of the proxy. */
    copy = NULL;
    hr = CoCopyProxy(p, &copy);
    printf("sec %s copy hr=%08lx p=%s", x->label, (unsigned long)hr, rel(copy, o, p));
    if (copy) {
        CoSetProxyBlanket(p, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, NULL, EOAC_NONE);
        sec_blanket("p", p);
        sec_blanket("copy", copy);
        IUnknown_QueryInterface(p, &IID_IUnknown, (void **)&u1);
        IUnknown_QueryInterface(copy, &IID_IUnknown, (void **)&u2);
        printf(" same-identity=%d", u1 && u1 == u2);
        if (u2) IUnknown_Release(u2);
        u2 = NULL;
        q = NULL;
        IUnknown_QueryInterface(copy, &IID_IPersist, (void **)&q);
        printf(" qi-persist=%s is-p=%d", rel(q, o, copy), q == p);
        if (q) IUnknown_Release(q);
        o->ran_on = 0;
        hr = IPersist_GetClassID((IPersist *)copy, &c);
        printf(" call=%08lx ran=%s addref=%lu", (unsigned long)hr, who(o->ran_on), IUnknown_AddRef(copy));
        IUnknown_Release(copy);
        printf(" release=%lu", IUnknown_Release(copy));
    }
    printf("\n");
    /* IClientSecurity. */
    hr = IUnknown_QueryInterface(p, &IID_IClientSecurity_, (void **)&cs);
    printf("sec %s cs hr=%08lx", x->label, (unsigned long)hr);
    if (cs) {
        IUnknown_QueryInterface(p, &IID_IClientSecurity_, (void **)&cs2);
        IUnknown_QueryInterface((IUnknown *)cs, &IID_IUnknown, (void **)&u2);
        q = NULL;
        IUnknown_QueryInterface((IUnknown *)cs, &IID_IPersist, (void **)&q);
        printf(" twice=%d identity=%d qi-persist=%s addref=%lu", cs == cs2, u1 && u1 == u2, rel(q, o, p), IUnknown_AddRef((IUnknown *)cs));
        printf(" release=%lu", IUnknown_Release((IUnknown *)cs));
        if (q) IUnknown_Release(q);
        if (u2) IUnknown_Release(u2);
        if (cs2) IUnknown_Release((IUnknown *)cs2);
        cs_blanket("query", cs, p);
        hr = IClientSecurity_SetBlanket(cs, p, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_DELEGATE, NULL, EOAC_NONE);
        printf(" set=%08lx", (unsigned long)hr);
        cs_blanket("then", cs, p);
        cs_blanket("object", cs, (IUnknown *)&mine->persist);
        cs_blanket("self", cs, (IUnknown *)cs);
        hr = IClientSecurity_SetBlanket(cs, (IUnknown *)&mine->persist, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, NULL, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, NULL,
                                        EOAC_NONE);
        printf(" set-object=%08lx", (unsigned long)hr);
        copy = (IUnknown *)(ULONG_PTR)0xAAAA;
        hr = IClientSecurity_CopyProxy(cs, p, &copy);
        printf(" copy=%08lx:%s", (unsigned long)hr, rel(copy, o, p));
        if (SUCCEEDED(hr) && copy) IUnknown_Release(copy);
        copy = (IUnknown *)(ULONG_PTR)0xAAAA;
        hr = IClientSecurity_CopyProxy(cs, (IUnknown *)&mine->persist, &copy);
        printf(" copy-object=%08lx:%s", (unsigned long)hr, rel(copy, mine, NULL));
        IUnknown_Release((IUnknown *)cs);
    }
    printf("\n");
    /* IMultiQI. */
    hr = IUnknown_QueryInterface(p, &IID_IMultiQI_, (void **)&mq);
    printf("sec %s multiqi hr=%08lx", x->label, (unsigned long)hr);
    if (mq) {
        MULTI_QI list[4];
        int i;
        memset(list, 0, sizeof list);
        list[0].pIID = &IID_IDispatch;
        list[1].pIID = &IID_ICustom1622;
        list[2].pIID = &IID_IPersist;
        list[3].pIID = &IID_IStream;
        for (i = 0; i < 4; i++) list[i].pItf = (IUnknown *)(ULONG_PTR)0xAAAA;
        hr = IMultiQI_QueryMultipleInterfaces((IMultiQI *)mq, 4, list);
        printf(" query=%08lx", (unsigned long)hr);
        for (i = 0; i < 4; i++) {
            printf(" %d=%08lx:%s", i, (unsigned long)list[i].hr, rel(list[i].pItf, o, p));
            if (SUCCEEDED(list[i].hr) && list[i].pItf && list[i].pItf != (IUnknown *)(ULONG_PTR)0xAAAA) IUnknown_Release(list[i].pItf);
        }
        for (i = 0; i < 4; i++) {
            list[i].pItf = NULL;
            list[i].hr = 0xAAAA;
        }
        hr = IMultiQI_QueryMultipleInterfaces((IMultiQI *)mq, 4, list);
        printf(" null=%08lx", (unsigned long)hr);
        for (i = 0; i < 4; i++) {
            printf(" %d=%08lx:%s", i, (unsigned long)list[i].hr, rel(list[i].pItf, o, p));
            if (SUCCEEDED(list[i].hr) && list[i].pItf) IUnknown_Release(list[i].pItf);
        }
        list[0].pIID = &IID_IDispatch;
        list[0].pItf = NULL;
        list[0].hr = 0xAAAA;
        list[1].pIID = &IID_IPersist;
        list[1].pItf = NULL;
        list[1].hr = 0xAAAA;
        hr = IMultiQI_QueryMultipleInterfaces((IMultiQI *)mq, 2, list);
        printf(" all=%08lx:%08lx:%08lx", (unsigned long)hr, (unsigned long)list[0].hr, (unsigned long)list[1].hr);
        for (i = 0; i < 2; i++)
            if (SUCCEEDED(list[i].hr) && list[i].pItf) IUnknown_Release(list[i].pItf);
        list[0].pIID = &IID_ICustom1622;
        list[0].pItf = NULL;
        list[0].hr = 0xAAAA;
        hr = IMultiQI_QueryMultipleInterfaces((IMultiQI *)mq, 1, list);
        printf(" none=%08lx:%08lx", (unsigned long)hr, (unsigned long)list[0].hr);
        hr = IMultiQI_QueryMultipleInterfaces((IMultiQI *)mq, 0, list);
        printf(" zero=%08lx", (unsigned long)hr);
        IUnknown_Release(mq);
    }
    printf("\n");
    /* IRpcOptions. */
    hr = IUnknown_QueryInterface(p, &IID_IRpcOptions_, (void **)&ro);
    printf("sec %s rpcoptions hr=%08lx", x->label, (unsigned long)hr);
    if (ro) {
        ULONG_PTR value = 0xAAAA;
        hr = IRpcOptions_Query((IRpcOptions *)ro, p, 1, &value);
        printf(" timeout=%08lx:%lx", (unsigned long)hr, (unsigned long)value);
        value = 0xAAAA;
        hr = IRpcOptions_Query((IRpcOptions *)ro, p, 2, &value);
        printf(" locality=%08lx:%lx", (unsigned long)hr, (unsigned long)value);
        hr = IRpcOptions_Set((IRpcOptions *)ro, p, 1, 5);
        value = 0xAAAA;
        printf(" set-timeout=%08lx", (unsigned long)hr);
        hr = IRpcOptions_Query((IRpcOptions *)ro, p, 1, &value);
        printf(":%08lx:%lx", (unsigned long)hr, (unsigned long)value);
        hr = IRpcOptions_Set((IRpcOptions *)ro, p, 2, 1);
        printf(" set-locality=%08lx", (unsigned long)hr);
        value = 0xAAAA;
        hr = IRpcOptions_Query((IRpcOptions *)ro, p, 7, &value);
        printf(" other=%08lx:%lx", (unsigned long)hr, (unsigned long)value);
        value = 0xAAAA;
        hr = IRpcOptions_Query((IRpcOptions *)ro, (IUnknown *)&mine->persist, 1, &value);
        printf(" object=%08lx:%lx", (unsigned long)hr, (unsigned long)value);
        IUnknown_Release(ro);
    }
    printf("\n");
    /* ICallFactory. */
    hr = IUnknown_QueryInterface(p, &IID_ICallFactory_, (void **)&cf);
    printf("sec %s callfactory hr=%08lx", x->label, (unsigned long)hr);
    if (cf) {
        IUnknown *call = (IUnknown *)(ULONG_PTR)0xAAAA;
        hr = ICallFactory_CreateCall((ICallFactory *)cf, &IID_IPersist, NULL, &IID_IUnknown, &call);
        printf(" create=%08lx:%s", (unsigned long)hr, rel(call, o, p));
        if (SUCCEEDED(hr) && call && call != (IUnknown *)(ULONG_PTR)0xAAAA) IUnknown_Release(call);
        IUnknown_Release(cf);
    }
    printf("\n");
    /* IMarshal. */
    hr = IUnknown_QueryInterface(p, &IID_IMarshal, (void **)&m);
    printf("sec %s marshal hr=%08lx", x->label, (unsigned long)hr);
    if (m) {
        DWORD size = 0xAAAA;
        memset(&c, 0xAA, sizeof c);
        hr = IMarshal_GetUnmarshalClass((IMarshal *)m, &IID_IPersist, p, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL, &c);
        printf(" class=%08lx:", (unsigned long)hr);
        pguid(&c);
        hr = IMarshal_GetMarshalSizeMax((IMarshal *)m, &IID_IPersist, p, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL, &size);
        printf(" size=%08lx:%lu", (unsigned long)hr, size);
        size = 0xAAAA;
        hr = IMarshal_GetMarshalSizeMax((IMarshal *)m, &IID_IPersist, p, MSHCTX_LOCAL, NULL, MSHLFLAGS_NORMAL, &size);
        printf(" size-local=%08lx:%lu", (unsigned long)hr, size);
        memset(&c, 0xAA, sizeof c);
        hr = IMarshal_GetUnmarshalClass((IMarshal *)m, &IID_IPersist, p, MSHCTX_LOCAL, NULL, MSHLFLAGS_NORMAL, &c);
        printf(" class-local=%08lx:", (unsigned long)hr);
        pguid(&c);
        IUnknown_Release(m);
    }
    printf("\n");
    /* IProxyManager. */
    hr = IUnknown_QueryInterface(p, &IID_IProxyManager_, (void **)&pm);
    printf("sec %s proxymanager hr=%08lx p=%s", x->label, (unsigned long)hr, rel(pm, o, p));
    if (pm) {
        u2 = NULL;
        IUnknown_QueryInterface(pm, &IID_IUnknown, (void **)&u2);
        printf(" identity=%d is-unknown=%d", u1 && u1 == u2, pm == u1);
        if (u2) IUnknown_Release(u2);
        IUnknown_Release(pm);
    }
    printf("\n");
    if (u1) IUnknown_Release(u1);
    printf("sec %s release left=%lu", x->label, IUnknown_Release(p));
    Sleep(100);
    printf(" refs=%ld\n", o->refs);
}

static void sec_case(const char *label, DWORD owner_kind, DWORD caller_kind) {
    Apt a;
    XCase x;
    memset(&a, 0, sizeof a);
    apt_start(&a, owner_kind, job_marshal_persist);
    x.label = label;
    x.owner = &a;
    run_in(caller_kind, sec_body, &x, 20000);
    apt_stop(&a);
    printf("sec %s end refs=%ld\n", label, a.obj->refs);
}

static void sec_round(void) {
    sec_case("sta-sta", COINIT_APARTMENTTHREADED, COINIT_APARTMENTTHREADED);
    sec_case("mta-sta", COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED);
}

/* ------------------------------------------------------- mta (#1669) */

typedef struct Seen {
    DWORD tid;
    int apt, q;
    HRESULT chr;
    DWORD ctid;
    DWORD proc;
    ULONG_PTR token;
} Seen;
static Seen seen;
static DWORD joined_tid;
static ULONG_PTR mta_token, owner_token;
static const char *mta_label;

static void see(Seen *s) {
    APTTYPE t = (APTTYPE)-1;
    APTTYPEQUALIFIER q = (APTTYPEQUALIFIER)-1;
    ULONG_PTR tok = 0;
    s->tid = GetCurrentThreadId();
    s->apt = SUCCEEDED(CoGetApartmentType(&t, &q)) ? (int)t : -1;
    s->q = (int)q;
    s->ctid = 0xAAAA;
    s->chr = CoGetCallerTID(&s->ctid);
    s->proc = CoGetCurrentProcess();
    s->token = SUCCEEDED(CoGetContextToken(&tok)) ? tok : 0;
}
static void hook_see(Obj *o) { see(&seen); }

static const char *who2(DWORD tid) {
    if (tid == 0xAAAA) return "untouched";
    if (tid && tid == joined_tid) return "joined";
    return who(tid);
}
static const char *token_name(ULONG_PTR tok, const Seen *me) {
    if (!tok) return "none";
    if (tok == me->token) return "caller";
    if (tok == owner_token) return "owner";
    if (tok == mta_token) return "mta";
    return "other";
}
/* What the callee saw (`seen`), against the caller (`me`). */
static void print_seen(HRESULT hr, const Seen *me) {
    printf(" hr=%08lx ran=%s apt=%s q=%d callertid hr=%08lx tid=%s proc=%s token=%s", (unsigned long)hr, who2(seen.tid), apt_name(seen.apt), seen.q,
           (unsigned long)seen.chr, who2(seen.ctid), seen.proc == me->proc ? "same" : "other", token_name(seen.token, me));
}

static void job_mta_token(Apt *a) { CoGetContextToken(&mta_token); }
static void job_token_marshal(Apt *a) {
    job_marshal_persist(a);
    CoGetContextToken(&owner_token);
}

static void mta_call_body(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    CLSID c;
    Seen me, first;
    HRESULT hr;
    see(&me);
    hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    printf("mta %s unmarshal hr=%08lx p=%s caller apt=%s q=%d\n", mta_label, (unsigned long)hr, rel(p, a->obj, NULL), apt_name(me.apt), me.q);
    if (FAILED(hr) || !p) return;
    a->obj->hook = hook_see;
    memset(&seen, 0, sizeof seen);
    hr = IPersist_GetClassID((IPersist *)p, &c);
    first = seen;
    printf("mta %s call", mta_label);
    print_seen(hr, &me);
    memset(&seen, 0, sizeof seen);
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf(" again hr=%08lx same-thread=%d\n", (unsigned long)hr, seen.tid == first.tid);
    a->obj->hook = NULL;
    IUnknown_Release((IUnknown *)p);
}

static void mta_case(const char *label, DWORD owner_kind, DWORD caller_kind) {
    Apt a, j;
    memset(&a, 0, sizeof a);
    memset(&j, 0, sizeof j);
    apt_start(&j, COINIT_MULTITHREADED, job_mta_token);
    joined_tid = j.tid;
    apt_start(&a, owner_kind, job_token_marshal);
    mta_label = label;
    run_in(caller_kind, mta_call_body, &a, 20000);
    apt_stop(&a);
    apt_stop(&j);
    joined_tid = 0;
}

static LONG conc_in, conc_most, conc_n;
static DWORD conc_tid[2];
static IStream *conc_stream2;
static void hook_slow(Obj *o) {
    LONG n = InterlockedIncrement(&conc_in);
    LONG i = InterlockedIncrement(&conc_n) - 1;
    if (i < 2) conc_tid[i] = GetCurrentThreadId();
    if (n > conc_most) conc_most = n;
    Sleep(400);
    InterlockedDecrement(&conc_in);
}
static DWORD WINAPI conc_main(void *p) {
    void *q = NULL;
    CLSID c;
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (SUCCEEDED(CoGetInterfaceAndReleaseStream((IStream *)p, &IID_IPersist, &q)) && q) {
        IPersist_GetClassID((IPersist *)q, &c);
        IUnknown_Release((IUnknown *)q);
    }
    CoUninitialize();
    return 0;
}
static void job_two_streams(Apt *a) {
    job_marshal_persist(a);
    CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&a->obj->persist, &conc_stream2);
}
static void mta_concurrent(void) {
    Apt a;
    HANDLE t[2];
    memset(&a, 0, sizeof a);
    apt_start(&a, COINIT_MULTITHREADED, job_two_streams);
    a.obj->hook = hook_slow;
    conc_in = conc_most = conc_n = 0;
    conc_tid[0] = conc_tid[1] = 0;
    t[0] = CreateThread(NULL, 0, conc_main, a.stream, 0, NULL);
    t[1] = CreateThread(NULL, 0, conc_main, conc_stream2, 0, NULL);
    WaitForMultipleObjects(2, t, TRUE, 20000);
    printf("mta concurrent calls=%ld most=%ld distinct=%d owner=%d\n", conc_n, conc_most, conc_tid[0] != conc_tid[1], conc_tid[0] == a.tid || conc_tid[1] == a.tid);
    CloseHandle(t[0]);
    CloseHandle(t[1]);
    a.obj->hook = NULL;
    apt_stop(&a);
}

static void mta_noapt(void *arg) {
    APTTYPE t = (APTTYPE)-1;
    APTTYPEQUALIFIER q = (APTTYPEQUALIFIER)-1;
    ULONG_PTR tok = 0;
    HRESULT hr = CoGetApartmentType(&t, &q);
    HRESULT h2 = CoGetContextToken(&tok);
    printf("%s apt hr=%08lx t=%d q=%d token hr=%08lx\n", (const char *)arg, (unsigned long)hr, (int)t, (int)q, (unsigned long)h2);
}

static void mta_dead_before(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    CLSID c;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    printf("mta dead gone-before unmarshal hr=%08lx p=%s", (unsigned long)hr, rel(p, a->obj, NULL));
    if (SUCCEEDED(hr) && p && p != (void *)(ULONG_PTR)0xAAAA) {
        hr = IPersist_GetClassID((IPersist *)p, &c);
        printf(" call hr=%08lx", (unsigned long)hr);
        printf(" release=%lu", IUnknown_Release((IUnknown *)p));
    }
    printf("\n");
}

static void mta_dead_after(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = NULL;
    CLSID c;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    printf("mta dead gone-after unmarshal hr=%08lx p=%s", (unsigned long)hr, rel(p, a->obj, NULL));
    if (!p) {
        printf("\n");
        return;
    }
    a->obj->ran_on = 0;
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf(" alive-call hr=%08lx ran=%s", (unsigned long)hr, who(a->obj->ran_on));
    apt_stop(a);
    printf(" refs-at-end=%ld", a->obj->refs);
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf(" call hr=%08lx", (unsigned long)hr);
    {
        void *q = NULL;
        hr = IUnknown_QueryInterface((IUnknown *)p, &IID_IDispatch, &q);
        printf(" qi hr=%08lx", (unsigned long)hr);
        if (q) IUnknown_Release((IUnknown *)q);
    }
    printf(" release=%lu\n", IUnknown_Release((IUnknown *)p));
}

static void mta_round(void) {
    Apt a;
    mta_case("mta-sta", COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED);
    mta_case("mta-mta", COINIT_MULTITHREADED, COINIT_MULTITHREADED);
    mta_case("mta-implicit", COINIT_MULTITHREADED, NOINIT);
    mta_case("sta-sta", COINIT_APARTMENTTHREADED, COINIT_APARTMENTTHREADED);
    mta_case("sta-mta", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED);
    mta_case("sta-implicit", COINIT_APARTMENTTHREADED, NOINIT);
    mta_concurrent();
    memset(&a, 0, sizeof a);
    apt_start(&a, COINIT_MULTITHREADED, job_marshal_persist);
    pump_tag = "mta pump";
    run_in(COINIT_APARTMENTTHREADED, pump_body, &a, 20000);
    pump_tag = "pump";
    run_in(NOINIT, mta_noapt, "mta implicit-alive", 10000);
    apt_stop(&a);
    run_in(NOINIT, mta_noapt, "mta implicit-gone", 10000);
    memset(&a, 0, sizeof a);
    a.leave = 1;
    apt_start(&a, COINIT_MULTITHREADED, job_marshal_persist);
    WaitForSingleObject(a.thread, 10000);
    printf("mta dead gone-before refs=%ld\n", a.obj->refs);
    run_in(COINIT_APARTMENTTHREADED, mta_dead_before, &a, 10000);
    CloseHandle(a.thread);
    memset(&a, 0, sizeof a);
    apt_start(&a, COINIT_MULTITHREADED, job_marshal_persist);
    run_in(COINIT_APARTMENTTHREADED, mta_dead_after, &a, 20000);
}

/* ------------------------------------------------------- cbk (#1674) */

static const GUID IID_INoReentrancy_ = {0x0A299774, 0x3E4E, 0xFC42, {0x1D, 0x9D, 0x72, 0xCE, 0xE1, 0x05, 0xCA, 0x57}};
static IContextCallback *ctx_cb;
static ComCallData *cb_param_seen;
static ComCallData cb_param_copy;
static HRESULT cb_ret;
static const char *cbk_label;

static HRESULT __stdcall cb_fn(ComCallData *d) {
    see(&seen);
    cb_param_seen = d;
    if (d) cb_param_copy = *d;
    return cb_ret;
}

static void job_context(Apt *a) {
    ctx_cb = NULL;
    CoGetObjectContext(&IID_IContextCallback, (void **)&ctx_cb);
    CoGetContextToken(&owner_token);
    job_marshal_persist(a);
}

static void cbk_call(const char *iname, const GUID *iid, ULONG method, HRESULT ret) {
    ComCallData d;
    Seen me;
    HRESULT hr;
    DWORD t0, t1;
    see(&me);
    memset(&seen, 0, sizeof seen);
    memset(&cb_param_copy, 0, sizeof cb_param_copy);
    cb_param_seen = NULL;
    d.dwDispid = 0x1622;
    d.dwReserved = 0x2216;
    d.pUserDefined = &d;
    cb_ret = ret;
    t0 = GetTickCount();
    hr = IContextCallback_ContextCallback(ctx_cb, cb_fn, &d, iid, method, NULL);
    t1 = GetTickCount();
    printf("cbk %s %s/%lu ret=%08lx", cbk_label, iname, method, (unsigned long)ret);
    print_seen(hr, &me);
    printf(" param=%s fields=%d took=%s\n", cb_param_seen == &d ? "same" : cb_param_seen ? "copy" : "none",
           cb_param_copy.dwDispid == 0x1622 && cb_param_copy.dwReserved == 0x2216 && cb_param_copy.pUserDefined == &d, t1 - t0 >= 400 ? "long" : "short");
}

static void cbk_info(void) {
    IComThreadingInfo *ti = NULL;
    IUnknown *u = NULL;
    APTTYPE t = (APTTYPE)-1;
    THDTYPE th = (THDTYPE)-1;
    HRESULT hr, h1 = E_FAIL, h2 = E_FAIL, hu;
    hr = IContextCallback_QueryInterface(ctx_cb, &IID_IComThreadingInfo, (void **)&ti);
    if (ti) {
        h1 = IComThreadingInfo_GetCurrentApartmentType(ti, &t);
        h2 = IComThreadingInfo_GetCurrentThreadType(ti, &th);
        IComThreadingInfo_Release(ti);
    }
    hu = IContextCallback_QueryInterface(ctx_cb, &IID_IUnknown, (void **)&u);
    printf("cbk %s info qi=%08lx apt hr=%08lx t=%d thread hr=%08lx t=%d unknown hr=%08lx is-token=%d\n", cbk_label, (unsigned long)hr, (unsigned long)h1, (int)t,
           (unsigned long)h2, (int)th, (unsigned long)hu, (ULONG_PTR)u == owner_token);
    if (u) IUnknown_Release(u);
}

static void cbk_full(void *arg) {
    cbk_call("enumvariant", &IID_IEnumVARIANT, 3, S_OK);
    cbk_call("enumvariant", &IID_IEnumVARIANT, 3, 0x00041622);
    cbk_call("enumvariant", &IID_IEnumVARIANT, 3, 0x80041622);
    cbk_call("noreentrancy", &IID_INoReentrancy_, 5, S_OK);
    cbk_call("unknown", &IID_IUnknown, 0, S_OK);
    cbk_call("unknown", &IID_IUnknown, 2, S_OK);
    cbk_call("unknown", &IID_IUnknown, 5, S_OK);
    cbk_call("dispatch", &IID_IDispatch, 6, S_OK);
    cbk_call("custom", &IID_ICustom1622, 3, S_OK);
    cbk_info();
}
static void cbk_one(void *arg) { cbk_call("enumvariant", &IID_IEnumVARIANT, 3, S_OK); }
static void cbk_one_info(void *arg) {
    cbk_one(arg);
    cbk_info();
}

static void cbk_case(const char *label, DWORD owner_kind, DWORD caller_kind, void (*fn)(void *), DWORD delay, int nopump, int leave) {
    Apt a, j;
    memset(&a, 0, sizeof a);
    memset(&j, 0, sizeof j);
    apt_start(&j, COINIT_MULTITHREADED, job_mta_token);
    joined_tid = j.tid;
    a.delay = delay;
    a.nopump = nopump;
    a.leave = leave;
    apt_start(&a, owner_kind, job_context);
    if (leave) WaitForSingleObject(a.thread, 10000);
    cbk_label = label;
    run_in(caller_kind, fn, &a, 20000);
    apt_stop(&a);
    apt_stop(&j);
    joined_tid = 0;
    if (ctx_cb) IContextCallback_Release(ctx_cb);
    ctx_cb = NULL;
}

/* A call through a proxy into an STA that ends without pumping. */
static void cbk_pending_call(void *arg) {
    Apt *a = (Apt *)arg;
    void *p = NULL;
    CLSID c;
    DWORD t0, t1;
    HRESULT hr = CoGetInterfaceAndReleaseStream(a->stream, &IID_IPersist, &p);
    printf("cbk %s unmarshal hr=%08lx p=%s", cbk_label, (unsigned long)hr, rel(p, a->obj, NULL));
    if (p) {
        a->obj->ran_on = 0;
        t0 = GetTickCount();
        hr = IPersist_GetClassID((IPersist *)p, &c);
        t1 = GetTickCount();
        printf(" call hr=%08lx ran=%s took=%s", (unsigned long)hr, who(a->obj->ran_on), t1 - t0 >= 400 ? "long" : "short");
        printf(" refs=%ld release=%lu", a->obj->refs, IUnknown_Release((IUnknown *)p));
    }
    printf("\n");
}

static void cbk_uninit(void *arg) {
    APTTYPE t = (APTTYPE)-1;
    APTTYPEQUALIFIER q = (APTTYPEQUALIFIER)-1;
    ULONG_PTR tok = 0;
    HRESULT hr, h2, h3;
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    CoUninitialize();
    hr = CoGetApartmentType(&t, &q);
    h2 = CoGetContextToken(&tok);
    h3 = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    printf("cbk %s after-uninit apt hr=%08lx t=%d q=%d token hr=%08lx token=%s reinit-mta=%08lx\n", (const char *)arg, (unsigned long)hr, (int)t, (int)q,
           (unsigned long)h2, tok == 0 ? "none" : tok == mta_token ? "mta" : "other", (unsigned long)h3);
    if (SUCCEEDED(h3)) CoUninitialize();
}

static void job_git_only(Apt *a) {
    IGlobalInterfaceTable *g = git_of();
    a->obj = obj_new();
    a->hr = IGlobalInterfaceTable_RegisterInterfaceInGlobal(g, (IUnknown *)&a->obj->persist, &IID_IPersist, &a->cookie);
    a->refs_after = a->obj->refs;
    IGlobalInterfaceTable_Release(g);
}

static void cbk_round(void) {
    cbk_case("mta-sta", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, cbk_full, 0, 0, 0);
    cbk_case("sta-sta", COINIT_APARTMENTTHREADED, COINIT_APARTMENTTHREADED, cbk_one_info, 0, 0, 0);
    cbk_case("none-sta", COINIT_APARTMENTTHREADED, NOINIT, cbk_one, 0, 0, 0);
    cbk_case("sta-mta", COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED, cbk_one_info, 0, 0, 0);
    cbk_case("mta-mta", COINIT_MULTITHREADED, COINIT_MULTITHREADED, cbk_one, 0, 0, 0);
    cbk_case("implicit-mta", COINIT_MULTITHREADED, NOINIT, cbk_one, 0, 0, 0);
    cbk_case("late", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, cbk_one, 1500, 0, 0);
    cbk_case("ended", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, cbk_one_info, 0, 0, 1);
    cbk_case("uninit-callback", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, cbk_one, 1500, 1, 0);
    cbk_case("uninit-call", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, cbk_pending_call, 1500, 1, 0);
    {
        Apt j;
        memset(&j, 0, sizeof j);
        run_in(NOINIT, cbk_uninit, "no-mta", 10000);
        apt_start(&j, COINIT_MULTITHREADED, job_mta_token);
        run_in(NOINIT, cbk_uninit, "with-mta", 10000);
        apt_stop(&j);
    }
    {
        Apt a;
        IGlobalInterfaceTable *g;
        void *p = (void *)(ULONG_PTR)0xAAAA;
        HRESULT hr, h2;
        memset(&a, 0, sizeof a);
        a.leave = 1;
        apt_start(&a, COINIT_APARTMENTTHREADED, job_git_only);
        WaitForSingleObject(a.thread, 10000);
        CloseHandle(a.thread);
        g = git_of();
        printf("cbk git register hr=%08lx refs=%ld refs-at-end=%ld", (unsigned long)a.hr, a.refs_after, a.obj->refs);
        hr = IGlobalInterfaceTable_GetInterfaceFromGlobal(g, a.cookie, &IID_IPersist, &p);
        printf(" get hr=%08lx p=%s", (unsigned long)hr, rel(p, a.obj, NULL));
        if (SUCCEEDED(hr) && p && p != (void *)(ULONG_PTR)0xAAAA) {
            CLSID c;
            h2 = IPersist_GetClassID((IPersist *)p, &c);
            printf(" call hr=%08lx", (unsigned long)h2);
            IUnknown_Release((IUnknown *)p);
        }
        hr = IGlobalInterfaceTable_RevokeInterfaceFromGlobal(g, a.cookie);
        printf(" revoke hr=%08lx refs=%ld\n", (unsigned long)hr, a.obj->refs);
        IGlobalInterfaceTable_Release(g);
    }
}

/* ------------------------------------------------------- ini (#1738) */


/* What the calling thread is in: CoGetApartmentType's HRESULT, type and
 * qualifier (-1: not written). */
static void ini_apt(const char *step) {
    APTTYPE t = (APTTYPE)-1;
    APTTYPEQUALIFIER q = (APTTYPEQUALIFIER)-1;
    HRESULT hr = CoGetApartmentType(&t, &q);
    printf(" %s=%08lx/%d/%d", step, (unsigned long)hr, (int)t, (int)q);
}
static void ini_hr(const char *step, HRESULT hr) { printf(" %s=%08lx", step, (unsigned long)hr); }
/* CoUninitialize `n` times, the apartment after each. */
static void ini_unwind(const char *tag, int n) {
    int i;
    char step[16];
    for (i = 1; i <= n; i++) {
        CoUninitialize();
        sprintf(step, "%s%d", tag, i);
        ini_apt(step);
    }
}

static void ini_sta(void *arg) {
    printf("ini sta");
    ini_apt("before");
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_apt("a");
    ini_hr("sta2", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_hr("coinit", CoInitialize(NULL));
    ini_hr("sta-ole1dde", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE));
    ini_hr("mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_apt("a");
    ini_hr("mta-speed", CoInitializeEx(NULL, COINIT_MULTITHREADED | COINIT_SPEED_OVER_MEMORY));
    ini_unwind("u", 6);
    ini_hr("then-mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_apt("a");
    ini_unwind("u", 2);
    printf("\n");
}

static void ini_mta(void *arg) {
    printf("ini mta");
    ini_hr("mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_apt("a");
    ini_hr("mta2", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_hr("mta-speed", CoInitializeEx(NULL, COINIT_MULTITHREADED | COINIT_SPEED_OVER_MEMORY));
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_hr("coinit", CoInitialize(NULL));
    ini_hr("ole", OleInitialize(NULL));
    ini_apt("a");
    ini_unwind("u", 5);
    ini_hr("then-sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_apt("a");
    ini_unwind("u", 2);
    printf("\n");
}

static void ini_ole(void *arg) {
    printf("ini ole");
    ini_hr("ole", OleInitialize(NULL));
    ini_apt("a");
    ini_hr("ole2", OleInitialize(NULL));
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_hr("mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    OleUninitialize();
    ini_apt("ou1");
    CoUninitialize();
    ini_apt("u1");
    OleUninitialize();
    ini_apt("ou2");
    OleUninitialize();
    ini_apt("ou3");
    ini_unwind("u", 2);
    printf("\n");
}

/* OleUninitialize alone undoes an OleInitialize's CoInitialize: how many
 * of them leave the apartment after two OleInitialize. */
static void ini_ole_only(void *arg) {
    printf("ini ole-only");
    ini_hr("ole", OleInitialize(NULL));
    ini_hr("ole2", OleInitialize(NULL));
    OleUninitialize();
    ini_apt("ou1");
    OleUninitialize();
    ini_apt("ou2");
    OleUninitialize();
    ini_apt("ou3");
    ini_hr("then-ole", OleInitialize(NULL));
    ini_apt("a");
    OleUninitialize();
    ini_apt("ou");
    printf("\n");
}

static void ini_ole_mta(void *arg) {
    printf("ini ole-after-mta");
    ini_hr("mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_hr("ole", OleInitialize(NULL));
    ini_apt("a");
    OleUninitialize();
    ini_apt("ou");
    ini_unwind("u", 2);
    printf("\n");
}

static void ini_co_ole(void *arg) {
    printf("ini ole-after-sta");
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_hr("ole", OleInitialize(NULL));
    ini_apt("a");
    OleUninitialize();
    ini_apt("ou");
    ini_unwind("u", 2);
    printf("\n");
}

static void ini_none(void *arg) {
    printf("ini none");
    CoUninitialize();
    ini_apt("u");
    OleUninitialize();
    ini_apt("ou");
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_unwind("u", 2);
    printf("\n");
}

static void ini_flag(void *arg) {
    DWORD f = (DWORD)(ULONG_PTR)arg;
    HRESULT hr = CoInitializeEx(NULL, f);
    printf("ini flags %08lx hr=%08lx", (unsigned long)f, (unsigned long)hr);
    ini_apt("a");
    ini_hr("again", CoInitializeEx(NULL, f));
    ini_unwind("u", 2);
    printf("\n");
}

static void ini_reserved(void *arg) {
    printf("ini reserved");
    ini_hr("coinitex", CoInitializeEx((void *)(ULONG_PTR)1, COINIT_APARTMENTTHREADED));
    ini_apt("a");
    ini_unwind("u", 1);
    ini_hr("coinit", CoInitialize((void *)(ULONG_PTR)1));
    ini_apt("a");
    ini_unwind("u", 1);
    ini_hr("ole", OleInitialize((void *)(ULONG_PTR)1));
    ini_apt("a");
    OleUninitialize();
    ini_apt("ou");
    printf("\n");
}

static HANDLE ini_ready, ini_stop;
static DWORD WINAPI ini_holder(void *p) {
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    SetEvent(ini_ready);
    WaitForSingleObject(ini_stop, 30000);
    CoUninitialize();
    return 0;
}

static void ini_implicit(void *arg) {
    printf("%s", (const char *)arg);
    ini_apt("before");
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_apt("a");
    ini_unwind("u", 1);
    ini_hr("mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_apt("a");
    ini_hr("mta2", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_unwind("u", 3);
    printf("\n");
}

static CO_MTA_USAGE_COOKIE ini_cookie;
static void ini_inc(void *arg) {
    HRESULT hr;
    printf("ini usage-inc");
    ini_apt("before");
    ini_cookie = NULL;
    hr = CoIncrementMTAUsage(&ini_cookie);
    printf(" inc=%08lx cookie=%s", (unsigned long)hr, ini_cookie ? "set" : "null");
    ini_apt("a");
    ini_hr("sta", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ini_apt("a");
    ini_unwind("u", 1);
    ini_hr("mta", CoInitializeEx(NULL, COINIT_MULTITHREADED));
    ini_apt("a");
    ini_unwind("u", 1);
    printf("\n");
}
static void ini_after(void *arg) {
    printf("%s", (const char *)arg);
    ini_apt("a");
    printf("\n");
}
/* (A second CoDecrementMTAUsage of the cookie ends the process with a
 * fail-fast exception, 0xC0000602, past any __except: run 51372467743.) */
static void ini_dec(void *arg) {
    HRESULT hr;
    printf("ini usage-dec");
    hr = CoDecrementMTAUsage(ini_cookie);
    printf(" dec=%08lx", (unsigned long)hr);
    ini_apt("a");
    printf("\n");
}

static void ini_round(void) {
    static const DWORD flags[] = {0, 1, 2, 3, 4, 6, 8, 0xA, 0xE, 0x10, 0x20, 0x40, 0x80, 0x100, 0x1000, 0x10000, 0x80000000u, 0xFFFFFFFFu};
    HRESULT h1, h2;
    int i;
    HANDLE t;
    run_in(NOINIT, ini_after, "ini base", 10000);
    h1 = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    h2 = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    printf("ini main sta=%08lx mta=%08lx", (unsigned long)h1, (unsigned long)h2);
    ini_apt("a");
    printf("\n");
    if (SUCCEEDED(h1)) CoUninitialize();
    run_in(NOINIT, ini_sta, NULL, 10000);
    run_in(NOINIT, ini_mta, NULL, 10000);
    run_in(NOINIT, ini_ole, NULL, 10000);
    run_in(NOINIT, ini_ole_only, NULL, 10000);
    run_in(NOINIT, ini_ole_mta, NULL, 10000);
    run_in(NOINIT, ini_co_ole, NULL, 10000);
    run_in(NOINIT, ini_none, NULL, 10000);
    for (i = 0; i < (int)(sizeof flags / sizeof flags[0]); i++) run_in(NOINIT, ini_flag, (void *)(ULONG_PTR)flags[i], 10000);
    run_in(NOINIT, ini_reserved, NULL, 10000);
    ini_ready = CreateEventA(NULL, TRUE, FALSE, NULL);
    ini_stop = CreateEventA(NULL, TRUE, FALSE, NULL);
    t = CreateThread(NULL, 0, ini_holder, NULL, 0, NULL);
    WaitForSingleObject(ini_ready, 10000);
    run_in(NOINIT, ini_implicit, "ini implicit", 10000);
    SetEvent(ini_stop);
    WaitForSingleObject(t, 10000);
    CloseHandle(t);
    run_in(NOINIT, ini_after, "ini holder-gone", 10000);
    run_in(NOINIT, ini_implicit, "ini no-mta", 10000);
    run_in(NOINIT, ini_inc, NULL, 10000);
    run_in(NOINIT, ini_after, "ini usage-other-thread", 10000);
    run_in(NOINIT, ini_implicit, "ini usage-implicit", 10000);
    run_in(NOINIT, ini_dec, NULL, 10000);
    CloseHandle(ini_ready);
    CloseHandle(ini_stop);
}

/* ---------------------------------------------------------------- xp */

/* (#1673) Marshalled data of another process: a child (`com1622 xp-child
 * PID`, this program again or the one named after `xp`) makes objects in
 * its STA, marshals them and hands the bytes over in shared memory; the
 * parent unmarshals and calls them. The child answers the parent's
 * commands between the messages it dispatches. */
typedef struct XpShared {
    DWORD child_pid, child_tid;
    HRESULT mhr[4];
    LONG size[4];
    BYTE data[4][512];
    LONG refs, refs_b;
    DWORD ran_on, ran_pid;
    int ran_apt;
    HRESULT caller_hr;
    DWORD caller_tid;
    HRESULT disc_hr;
    LONG command;
} XpShared;

static XpShared *xp;
static HANDLE xp_ask, xp_told;

static void xp_names(DWORD pid, char *map, char *ask, char *told) {
    sprintf(map, "Local\\com1673m-%lu", (unsigned long)pid);
    sprintf(ask, "Local\\com1673a-%lu", (unsigned long)pid);
    sprintf(told, "Local\\com1673t-%lu", (unsigned long)pid);
}

static void xp_hook(Obj *o) {
    xp->ran_on = o->ran_on;
    xp->ran_apt = o->ran_apt;
    xp->ran_pid = GetCurrentProcessId();
    xp->caller_tid = 0xFFFFFFFFu;
    xp->caller_hr = CoGetCallerTID(&xp->caller_tid);
}

/* Data `i`: `object` marshalled in `context` with `flags`. */
static void xp_marshal(int i, IUnknown *object, DWORD context, DWORD flags) {
    IStream *s = NULL;
    HGLOBAL g = NULL;
    LARGE_INTEGER zero = {0};
    ULARGE_INTEGER end;
    xp->mhr[i] = CreateStreamOnHGlobal(NULL, TRUE, &s);
    if (FAILED(xp->mhr[i])) return;
    xp->mhr[i] = CoMarshalInterface(s, &IID_IPersist, object, context, NULL, flags);
    IStream_Seek(s, zero, STREAM_SEEK_CUR, &end);
    xp->size[i] = (LONG)end.QuadPart;
    if (SUCCEEDED(GetHGlobalFromStream(s, &g)) && xp->size[i] <= 512) {
        memcpy(xp->data[i], GlobalLock(g), (size_t)xp->size[i]);
        GlobalUnlock(g);
    }
    IStream_Release(s);
}

static int xp_child(const char *parent) {
    char map[64], ask[64], told[64];
    HANDLE m;
    Obj *a, *b;
    MSG msg;
    xp_names((DWORD)strtoul(parent, NULL, 10), map, ask, told);
    m = OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, map);
    xp = m ? (XpShared *)MapViewOfFile(m, FILE_MAP_ALL_ACCESS, 0, 0, sizeof *xp) : NULL;
    xp_ask = OpenEventA(EVENT_ALL_ACCESS, FALSE, ask);
    xp_told = OpenEventA(EVENT_ALL_ACCESS, FALSE, told);
    if (!xp || !xp_ask || !xp_told) return 2;
    PeekMessageW(&msg, NULL, 0, 0, PM_NOREMOVE);
    a = obj_new();
    b = obj_new();
    a->hook = xp_hook;
    b->hook = xp_hook;
    xp->child_pid = GetCurrentProcessId();
    xp->child_tid = GetCurrentThreadId();
    xp_marshal(0, (IUnknown *)&a->persist, MSHCTX_LOCAL, MSHLFLAGS_NORMAL);
    xp_marshal(1, (IUnknown *)&a->persist, MSHCTX_LOCAL, MSHLFLAGS_TABLESTRONG);
    xp_marshal(2, (IUnknown *)&a->persist, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    xp_marshal(3, (IUnknown *)&b->persist, MSHCTX_LOCAL, MSHLFLAGS_NORMAL);
    xp->refs = a->refs;
    xp->refs_b = b->refs;
    SetEvent(xp_told);
    for (;;) {
        DWORD w = MsgWaitForMultipleObjects(1, &xp_ask, FALSE, INFINITE, QS_ALLINPUT);
        if (w == WAIT_OBJECT_0) {
            switch (xp->command) {
            case 1: /* the objects' reference counts */
                xp->refs = a->refs;
                xp->refs_b = b->refs;
                SetEvent(xp_told);
                break;
            case 2: /* no messages looked at for 1.5 s */
                SetEvent(xp_told);
                Sleep(1500);
                break;
            case 3: /* b disconnected */
                xp->disc_hr = CoDisconnectObject((IUnknown *)&b->persist, 0);
                xp->refs_b = b->refs;
                SetEvent(xp_told);
                break;
            case 4: /* the process ends at once */
                ExitProcess(0);
            }
            continue;
        }
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
    }
}

static void xp_command(LONG command) {
    xp->command = command;
    SetEvent(xp_ask);
    if (WaitForSingleObject(xp_told, 10000) != WAIT_OBJECT_0) printf(" told-hung");
}

static IPersist *xp_unmarshal(int i, HRESULT *hr) {
    IStream *s = NULL;
    IPersist *p = NULL;
    LARGE_INTEGER zero = {0};
    *hr = CreateStreamOnHGlobal(NULL, TRUE, &s);
    if (FAILED(*hr)) return NULL;
    IStream_Write(s, xp->data[i], (ULONG)xp->size[i], NULL);
    IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
    *hr = CoUnmarshalInterface(s, &IID_IPersist, (void **)&p);
    IStream_Release(s);
    return p;
}

static void xp_call(const char *label, IPersist *p) {
    CLSID c = {0};
    HRESULT hr;
    xp->ran_on = 0;
    xp->ran_pid = 0;
    xp->caller_hr = (HRESULT)0xFFFFFFFFu;
    hr = IPersist_GetClassID(p, &c);
    printf("%s hr=%08lx clsid=%d ran=%s pid=%s apt=%s caller-hr=%08lx caller=%s", label, (unsigned long)hr, IsEqualGUID(&c, &IID_ICustom1622),
           xp->ran_on == 0 ? "none" : xp->ran_on == xp->child_tid ? "owner" : "other",
           xp->ran_pid == 0 ? "none" : xp->ran_pid == xp->child_pid ? "child" : "other", xp->ran_on ? apt_name(xp->ran_apt) : "none",
           (unsigned long)xp->caller_hr,
           xp->ran_on == 0 ? "none" : xp->caller_tid == GetCurrentThreadId() ? "caller" : xp->caller_tid == 0 ? "zero" : "other");
}

static HWND xp_hwnd;
static volatile LONG xp_sent, xp_posted;
static DWORD xp_sent_at, xp_posted_at, xp_call_start;
static LRESULT CALLBACK xp_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_USER + 1) {
        xp_sent = 1;
        xp_sent_at = GetTickCount() - xp_call_start;
        return 0x1673;
    }
    if (m == WM_USER + 2) {
        xp_posted = 1;
        xp_posted_at = GetTickCount() - xp_call_start;
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}
static DWORD WINAPI xp_sender(void *p) {
    DWORD_PTR r = 0;
    Sleep(300);
    PostMessageW(xp_hwnd, WM_USER + 2, 0, 0);
    SendMessageTimeoutW(xp_hwnd, WM_USER + 1, 0, 0, SMTO_NORMAL, 5000, &r);
    return (DWORD)r;
}

static void xp_qi(const char *name, IPersist *p, REFIID r) {
    IUnknown *u = NULL;
    HRESULT hr = IPersist_QueryInterface(p, r, (void **)&u);
    printf(" %s=%08lx", name, (unsigned long)hr);
    if (u) IUnknown_Release(u);
}

static void xp_round(const char *child) {
    char map[64], ask[64], told[64], self[MAX_PATH], cmd[2 * MAX_PATH + 64];
    HANDLE m;
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    IPersist *p, *p2 = NULL, *pi3, *pb;
    IUnknown *u1 = NULL, *u2 = NULL;
    IDispatch *d = NULL;
    HRESULT hr;
    WNDCLASSW wc = {0};
    HANDLE t;
    DWORD took;
    xp_names(GetCurrentProcessId(), map, ask, told);
    m = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof *xp, map);
    xp = (XpShared *)MapViewOfFile(m, FILE_MAP_ALL_ACCESS, 0, 0, sizeof *xp);
    xp_ask = CreateEventA(NULL, FALSE, FALSE, ask);
    xp_told = CreateEventA(NULL, FALSE, FALSE, told);
    GetModuleFileNameA(NULL, self, sizeof self);
    sprintf(cmd, "\"%s\" xp-child %lu", child ? child : self, (unsigned long)GetCurrentProcessId());
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("xp no-child %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(xp_told, 10000) != WAIT_OBJECT_0) {
        printf("xp child-hung\n");
        TerminateProcess(pi.hProcess, 1);
        return;
    }
    printf("xp child=%s marshal=%08lx,%08lx,%08lx,%08lx size=%ld,%ld,%ld public=%lu,%lu,%lu bindings=%u,%u,%u refs=%ld\n", child ? "other" : "self",
           (unsigned long)xp->mhr[0], (unsigned long)xp->mhr[1], (unsigned long)xp->mhr[2], (unsigned long)xp->mhr[3], xp->size[0], xp->size[1],
           xp->size[2], *(DWORD *)&xp->data[0][28], *(DWORD *)&xp->data[1][28], *(DWORD *)&xp->data[2][28], *(WORD *)&xp->data[0][64],
           *(WORD *)&xp->data[1][64], *(WORD *)&xp->data[2][64], xp->refs);
    /* The normal LOCAL data. */
    p = xp_unmarshal(0, &hr);
    xp_command(1);
    printf("xp unmarshal hr=%08lx ptr=%d refs=%ld\n", (unsigned long)hr, p != NULL, xp->refs);
    if (!p) goto death;
    xp_call("xp call", p);
    printf("\n");
    {
        ULONG a1 = IPersist_AddRef(p), a2 = IPersist_AddRef(p);
        xp_command(1);
        printf("xp refs addref=%lu,%lu child-refs=%ld", a1, a2, xp->refs);
        a1 = IPersist_Release(p);
        a2 = IPersist_Release(p);
        xp_command(1);
        printf(" release=%lu,%lu child-refs=%ld\n", a1, a2, xp->refs);
    }
    printf("xp qi");
    xp_qi("dispatch", p, &IID_IDispatch);
    xp_qi("custom", p, &IID_ICustom1622);
    xp_qi("marshal", p, &IID_IMarshal);
    xp_qi("security", p, &IID_IClientSecurity_);
    xp_qi("multiqi", p, &IID_IMultiQI_);
    IPersist_QueryInterface(p, &IID_IUnknown, (void **)&u1);
    IPersist_QueryInterface(p, &IID_IUnknown, (void **)&u2);
    printf(" unk-same=%d unk-is-p=%d", u1 == u2, (void *)u1 == (void *)p);
    if (u1) IUnknown_Release(u1);
    if (u2) IUnknown_Release(u2);
    xp_command(1);
    printf(" child-refs=%ld\n", xp->refs);
    if (SUCCEEDED(IPersist_QueryInterface(p, &IID_IDispatch, (void **)&d))) {
        VARIANT arg, res;
        DISPPARAMS dp = {&arg, NULL, 1, 0};
        VariantInit(&res);
        V_VT(&arg) = VT_BSTR;
        V_BSTR(&arg) = SysAllocString(L"abcde");
        hr = IDispatch_Invoke(d, 3, &IID_NULL, 0, DISPATCH_METHOD, &dp, &res, NULL, NULL);
        printf("xp invoke hr=%08lx vt=%u value=%ld\n", (unsigned long)hr, V_VT(&res), V_VT(&res) == VT_I4 ? V_I4(&res) : -1);
        VariantClear(&arg);
        IDispatch_Release(d);
    }
    /* A child that does not look at its messages for 1.5 s; this
     * thread's window sent and posted to meanwhile. */
    wc.lpfnWndProc = xp_proc;
    wc.lpszClassName = L"Xp1673";
    RegisterClassW(&wc);
    xp_hwnd = CreateWindowW(L"Xp1673", L"", 0, 0, 0, 0, 0, NULL, NULL, NULL, NULL);
    xp_command(2);
    xp_sent = xp_posted = 0;
    xp_call_start = GetTickCount();
    t = CreateThread(NULL, 0, xp_sender, NULL, 0, NULL);
    xp_call("xp nap", p);
    took = GetTickCount() - xp_call_start;
    printf(" waited=%d sent-during=%d posted-during=%d", took >= 1000, xp_sent && xp_sent_at < took, xp_posted && xp_posted_at < took);
    WaitForSingleObject(t, 10000);
    {
        DWORD code = 0;
        MSG msg;
        GetExitCodeThread(t, &code);
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
        printf(" sent-answer=%lx posted-after=%d\n", code, xp_posted);
    }
    CloseHandle(t);
    DestroyWindow(xp_hwnd);
    /* MSHCTX_INPROC data in another process. */
    pi3 = xp_unmarshal(2, &hr);
    printf("xp inproc hr=%08lx ptr=%d", (unsigned long)hr, pi3 != NULL);
    if (pi3) {
        xp_call(" call", pi3);
        IPersist_Release(pi3);
    }
    printf("\n");
    /* b disconnected by its process (CoDisconnectObject). */
    pb = xp_unmarshal(3, &hr);
    xp_command(1);
    printf("xp disconnect unmarshal=%08lx refs-b=%ld", (unsigned long)hr, xp->refs_b);
    if (pb) {
        xp_command(3);
        printf(" disc=%08lx refs-b=%ld", (unsigned long)xp->disc_hr, xp->refs_b);
        xp_call(" call", pb);
        xp_qi("qi", pb, &IID_IDispatch);
        printf(" release=%lu", IPersist_Release(pb));
    }
    printf("\n");
    /* The table-strong data: unmarshalled twice. */
    p2 = xp_unmarshal(1, &hr);
    printf("xp table first=%08lx", (unsigned long)hr);
    if (p2) IPersist_Release(p2);
    p2 = xp_unmarshal(1, &hr);
    printf(" second=%08lx", (unsigned long)hr);
    printf(" release=%lu", IPersist_Release(p));
    p = NULL;
    xp_command(1);
    printf(" child-refs=%ld\n", xp->refs);
death:
    /* The child ends with a proxy held. */
    xp->command = 4;
    SetEvent(xp_ask);
    printf("xp death exit=%d", WaitForSingleObject(pi.hProcess, 10000) == WAIT_OBJECT_0);
    if (p2) {
        xp_call(" call", p2);
        xp_qi("qi", p2, &IID_IDispatch);
        printf(" addref=%lu", IPersist_AddRef(p2));
        printf(" release=%lu", IPersist_Release(p2));
        printf(" release=%lu", IPersist_Release(p2));
    }
    if (p) IPersist_Release(p);
    p2 = xp_unmarshal(1, &hr);
    printf(" unmarshal-after=%08lx ptr=%d\n", (unsigned long)hr, p2 != NULL);
    if (p2) IPersist_Release(p2);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

/* ------------------------------------------------------- ls and rot */

/* (#1793) Out-of-process activation: classes whose LocalServer32 is this
 * program (`com1622 ls-server MODE`); what CoCreateInstance and
 * CoGetClassObject with CLSCTX_LOCAL_SERVER do for each. (#1794) The
 * running object table between this process and a child of it
 * (`com1622 rot-child`). Both share a mapping of a fixed name: a server
 * COM starts knows nothing of its client. */
typedef struct LsShared {
    LONG starts;
    DWORD pid[16];
    char line[16][200];
    int elevated[16];
    DWORD level[16];
    HRESULT reghr[16], resumehr[16];
    DWORD ran_pid;
    LONG creates;
    LONG served[16];
    char cwd[16][120];
    DWORD ran_server;
    LONG command;
    HRESULT command_hr;
    DWORD parent_pid, rot_cookie;
    LONG rotlen;
    char rot[8192];
} LsShared;

static LsShared *ls;
static HANDLE ls_registered, ls_quit;

static const GUID CLSID_LS_UNREG = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x00}};
static const GUID CLSID_LS_MULTI = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x01}};
static const GUID CLSID_LS_MULTI2 = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x02}};
static const GUID CLSID_LS_SINGLE = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x03}};
static const GUID CLSID_LS_SUSP = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x04}};
static const GUID CLSID_LS_EXIT = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x05}};
static const GUID CLSID_LS_MISSING = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x06}};
static const GUID CLSID_LS_EMPTY = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x07}};
static const GUID CLSID_LS_UNQ = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x08}};
static const GUID CLSID_LS_STOP = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x0a}};
static const GUID CLSID_LS_IDLE = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x0b}};
static const GUID CLSID_LS_SVC = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x0c}};
static const GUID CLSID_LS_SVC2 = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x0d}};
static const GUID APPID_LS_SVC = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0xa0}};
static const GUID CLSID_LS_SELF = {0x17931793, 0x1793, 0x1793, {0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xcc, 0x09}};
static const GUID CLSID_ROT1794 = {0x17941794, 0x1794, 0x1794, {0x17, 0x94, 0x17, 0x94, 0x17, 0x94, 0xdd, 0x01}};
static const GUID CLSID_ACTIVE1794 = {0x17941794, 0x1794, 0x1794, {0x17, 0x94, 0x17, 0x94, 0x17, 0x94, 0xdd, 0x02}};

static int ls_open(int create) {
    HANDLE m = create ? CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof *ls, "Local\\com1793m")
                      : OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, "Local\\com1793m");
    ls = m ? (LsShared *)MapViewOfFile(m, FILE_MAP_ALL_ACCESS, 0, 0, sizeof *ls) : NULL;
    ls_registered = CreateEventA(NULL, FALSE, FALSE, "Local\\com1793r");
    ls_quit = CreateEventA(NULL, TRUE, FALSE, "Local\\com1793q");
    return ls != NULL;
}

/* The process's elevation (-1: not known) and integrity level's RID. */
static void ls_token(int *elevated, DWORD *level) {
    HANDLE t;
    TOKEN_ELEVATION e;
    BYTE buf[256];
    DWORD n;
    *elevated = -1;
    *level = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) return;
    if (GetTokenInformation(t, TokenElevation, &e, sizeof e, &n)) *elevated = (int)e.TokenIsElevated;
    if (GetTokenInformation(t, TokenIntegrityLevel, buf, sizeof buf, &n)) {
        PSID sid = ((TOKEN_MANDATORY_LABEL *)buf)->Label.Sid;
        *level = *GetSidSubAuthority(sid, (DWORD)(*GetSidSubAuthorityCount(sid) - 1));
    }
    CloseHandle(t);
}

static void ls_hook(Obj *o) { ls->ran_pid = GetCurrentProcessId(); }

/* The class factory every server registers: CreateInstance makes an Obj. */
typedef struct Factory {
    void **vt;
    LONG refs;
} Factory;
static HRESULT STDMETHODCALLTYPE f_qi(void *t, REFIID r, void **p) {
    *p = NULL;
    if (!IsEqualGUID(r, &IID_IUnknown) && !IsEqualGUID(r, &IID_IClassFactory)) return E_NOINTERFACE;
    *p = t;
    InterlockedIncrement(&((Factory *)t)->refs);
    return S_OK;
}
static ULONG STDMETHODCALLTYPE f_addref(void *t) { return InterlockedIncrement(&((Factory *)t)->refs); }
static ULONG STDMETHODCALLTYPE f_release(void *t) { return InterlockedDecrement(&((Factory *)t)->refs); }
static HRESULT STDMETHODCALLTYPE f_create(void *t, IUnknown *outer, REFIID r, void **p) {
    Obj *o;
    HRESULT hr;
    *p = NULL;
    InterlockedIncrement(&ls->creates);
    {
        LONG i;
        for (i = 0; i < 16; i++)
            if (ls->pid[i] == GetCurrentProcessId()) InterlockedIncrement(&ls->served[i]);
    }
    if (outer) return CLASS_E_NOAGGREGATION;
    o = obj_new();
    o->hook = ls_hook;
    hr = obj_qi(o, r, p);
    InterlockedDecrement(&o->refs);
    return hr;
}
static HRESULT STDMETHODCALLTYPE f_lock(void *t, BOOL lock) { return S_OK; }
static void *factory_vt[] = {(void *)f_qi, (void *)f_addref, (void *)f_release, (void *)f_create, (void *)f_lock};
static Factory factory = {factory_vt, 1};

static void ls_command_name(DWORD pid, char *name) { sprintf(name, "Local\\com1793c-%lu", (unsigned long)pid); }

/* A server COM (or the probe) started: registers its mode's class, pumps
 * its messages; revokes it when told. */
static int ls_server(const char *mode) {
    LONG i;
    DWORD cookie = 0, flags = REGCLS_MULTIPLEUSE;
    const GUID *clsid = &CLSID_LS_MULTI;
    HRESULT hr;
    char name[64];
    HANDLE waits[2];
    if (!ls_open(0)) return 2;
    i = InterlockedIncrement(&ls->starts) - 1;
    if (i < 16) {
        strncpy(ls->line[i], GetCommandLineA(), sizeof ls->line[i] - 1);
        ls->pid[i] = GetCurrentProcessId();
        ls_token(&ls->elevated[i], &ls->level[i]);
        GetCurrentDirectoryA(sizeof ls->cwd[i], ls->cwd[i]);
    }
    if (!strcmp(mode, "exit")) return 0;
    if (!strcmp(mode, "idle")) {
        WaitForSingleObject(ls_quit, 60000);
        return 0;
    }
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (!strcmp(mode, "multi2")) clsid = &CLSID_LS_MULTI2;
    if (!strcmp(mode, "single")) clsid = &CLSID_LS_SINGLE, flags = REGCLS_SINGLEUSE;
    if (!strcmp(mode, "susp")) clsid = &CLSID_LS_SUSP, flags = REGCLS_MULTIPLEUSE | REGCLS_SUSPENDED;
    if (!strcmp(mode, "unq")) clsid = &CLSID_LS_UNQ;
    if (!strcmp(mode, "stop")) clsid = &CLSID_LS_STOP;
    hr = CoRegisterClassObject(clsid, (IUnknown *)&factory, CLSCTX_LOCAL_SERVER, flags, &cookie);
    if (i < 16) ls->reghr[i] = hr;
    if (flags & REGCLS_SUSPENDED) {
        Sleep(1000);
        hr = CoResumeClassObjects();
        if (i < 16) ls->resumehr[i] = hr;
    }
    if (!strcmp(mode, "stop")) {
        ULONG up = CoAddRefServerProcess(), down = CoReleaseServerProcess();
        if (i < 16) ls->resumehr[i] = (HRESULT)(up * 16 + down);
    }
    SetEvent(ls_registered);
    ls_command_name(GetCurrentProcessId(), name);
    waits[0] = ls_quit;
    waits[1] = CreateEventA(NULL, FALSE, FALSE, name);
    for (;;) {
        MSG msg;
        DWORD w = MsgWaitForMultipleObjects(2, waits, FALSE, 60000, QS_ALLINPUT);
        if (w == WAIT_OBJECT_0 || w == WAIT_TIMEOUT) break;
        if (w == WAIT_OBJECT_0 + 1) {
            if (ls->command == 1) ls->command_hr = CoRevokeClassObject(cookie);
            SetEvent(ls_registered);
            continue;
        }
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
    }
    CoUninitialize();
    return 0;
}

static HKEY ls_root;
static void ls_key(const GUID *clsid, WCHAR *key) {
    WCHAR g[40];
    StringFromGUID2(clsid, g, 40);
    swprintf(key, 120, L"Software\\Classes\\CLSID\\%s", g);
}
/* `clsid`'s LocalServer32 (NULL: the key with no value). */
static void ls_register(const GUID *clsid, const char *line) {
    WCHAR key[160];
    HKEY k;
    ls_key(clsid, key);
    wcscat(key, L"\\LocalServer32");
    if (RegCreateKeyExW(ls_root, key, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL)) return;
    if (line) RegSetValueExA(k, NULL, 0, REG_SZ, (const BYTE *)line, (DWORD)strlen(line) + 1);
    RegCloseKey(k);
}
/* `clsid` named by AppID `appid`, whose LocalService is `service`. */
static void ls_service(const GUID *clsid, const GUID *appid, const char *service) {
    WCHAR key[160], g[40];
    HKEY k;
    StringFromGUID2(appid, g, 40);
    ls_key(clsid, key);
    if (!RegCreateKeyExW(ls_root, key, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL)) {
        RegSetValueExW(k, L"AppID", 0, REG_SZ, (const BYTE *)g, (DWORD)(wcslen(g) + 1) * 2);
        RegCloseKey(k);
    }
    swprintf(key, 160, L"Software\\Classes\\AppID\\%s", g);
    if (!RegCreateKeyExW(ls_root, key, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL)) {
        RegSetValueExA(k, "LocalService", 0, REG_SZ, (const BYTE *)service, (DWORD)strlen(service) + 1);
        RegCloseKey(k);
    }
}
static void ls_unregister(const GUID *clsid) {
    WCHAR key[160];
    ls_key(clsid, key);
    RegDeleteTreeW(ls_root, key);
}

/* Which process `pid` is: this one, the n-th server started, none. */
static const char *ls_who(DWORD pid) {
    static char name[16];
    LONG i;
    if (pid == 0) return "none";
    if (pid == GetCurrentProcessId()) return "self";
    for (i = 0; i < ls->starts && i < 16; i++)
        if (ls->pid[i] == pid) {
            sprintf(name, "s%ld", i);
            return name;
        }
    return "other";
}
static const char *ls_took(DWORD ms) { return ms < 700 ? "short" : ms < 5000 ? "seconds" : ms < 60000 ? "long" : "minutes"; }

static IPersist *ls_activate(const char *label, const GUID *clsid, DWORD context) {
    LONG before = ls->starts;
    DWORD t0 = GetTickCount(), took;
    IPersist *p = (IPersist *)(ULONG_PTR)1;
    HRESULT hr = CoCreateInstance(clsid, NULL, context, &IID_IPersist, (void **)&p);
    took = GetTickCount() - t0;
    printf("ls %s hr=%08lx out=%s started=%ld took=%s", label, (unsigned long)hr, p == (IPersist *)(ULONG_PTR)1 ? "untouched" : p ? "set" : "null",
           ls->starts - before, ls_took(took));
    if (p == (IPersist *)(ULONG_PTR)1) p = NULL;
    if (p) {
        CLSID c;
        ls->ran_pid = 0;
        hr = IPersist_GetClassID(p, &c);
        printf(" call=%08lx served=%s kind=%s", (unsigned long)hr, ls_who(ls->ran_pid), *(void ***)p == persist_vt ? "obj" : "proxy");
    }
    return p;
}

/* The server started last: its command line after the program, its token. */
static void ls_last_server(void) {
    LONG i = ls->starts - 1;
    const char *tail;
    if (i < 0 || i >= 16) return;
    tail = strstr(ls->line[i], "ls-server");
    printf(" quoted=%d line=[%s] elevated=%d level=%lx reg=%08lx", ls->line[i][0] == '"', tail ? tail : "?", ls->elevated[i], (unsigned long)ls->level[i],
           (unsigned long)ls->reghr[i]);
}

static void ls_round(void) {
    char self[MAX_PATH], line[2 * MAX_PATH], cmd[2 * MAX_PATH];
    WCHAR probe[160];
    HKEY k;
    int elevated;
    DWORD level, cookie = 0, cookie2 = 0, multi_pid;
    IPersist *p1, *p2, *p3, *p4, *p5;
    IClassFactory *cf = NULL;
    HRESULT hr;
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    if (!ls_open(1)) {
        printf("ls no-mapping\n");
        return;
    }
    ls->parent_pid = GetCurrentProcessId();
    GetModuleFileNameA(NULL, self, sizeof self);
    ls_token(&elevated, &level);
    ls_root = HKEY_LOCAL_MACHINE;
    ls_key(&CLSID_LS_UNREG, probe);
    if (RegCreateKeyExW(ls_root, probe, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL)) ls_root = HKEY_CURRENT_USER;
    else {
        RegCloseKey(k);
        RegDeleteTreeW(ls_root, probe);
    }
    printf("ls client elevated=%d level=%lx root=%s\n", elevated, (unsigned long)level, ls_root == HKEY_LOCAL_MACHINE ? "hklm" : "hkcu");
#define LS_LINE(mode) (sprintf(line, "\"%s\" ls-server %s", self, mode), line)
    ls_register(&CLSID_LS_MULTI, LS_LINE("multi"));
    ls_register(&CLSID_LS_MULTI2, LS_LINE("multi2"));
    ls_register(&CLSID_LS_SINGLE, LS_LINE("single"));
    ls_register(&CLSID_LS_SUSP, LS_LINE("susp"));
    ls_register(&CLSID_LS_EXIT, LS_LINE("exit"));
    ls_register(&CLSID_LS_MISSING, "\"C:\\nope1793\\nope1793.exe\" ls-server multi");
    ls_register(&CLSID_LS_EMPTY, NULL);
    sprintf(line, "%s ls-server unq", self);
    ls_register(&CLSID_LS_UNQ, line);
    ls_register(&CLSID_LS_STOP, LS_LINE("stop"));
    ls_register(&CLSID_LS_IDLE, LS_LINE("idle"));
    ls_service(&CLSID_LS_SVC, &APPID_LS_SVC, "Nope1793");
    ls_service(&CLSID_LS_SVC2, &APPID_LS_SVC, "Nope1793");
    ls_register(&CLSID_LS_SVC2, LS_LINE("multi"));

    ls_activate("unregistered", &CLSID_LS_UNREG, CLSCTX_LOCAL_SERVER);
    printf("\n");
    ls_activate("missing", &CLSID_LS_MISSING, CLSCTX_LOCAL_SERVER);
    printf("\n");
    ls_activate("empty", &CLSID_LS_EMPTY, CLSCTX_LOCAL_SERVER);
    printf("\n");
    ls_activate("inproc-only", &CLSID_LS_MULTI, CLSCTX_INPROC_SERVER);
    printf("\n");
    /* Registered, not running: started (with what command line). */
    p1 = ls_activate("start", &CLSID_LS_MULTI, CLSCTX_LOCAL_SERVER);
    ls_last_server();
    printf("\n");
    multi_pid = ls->starts > 0 ? ls->pid[ls->starts - 1] : 0;
    p2 = ls_activate("again", &CLSID_LS_MULTI, CLSCTX_LOCAL_SERVER);
    printf(" creates=%ld\n", ls->creates);
    if (p2) IPersist_Release(p2);
    p2 = ls_activate("all", &CLSID_LS_MULTI, CLSCTX_ALL);
    printf("\n");
    if (p2) IPersist_Release(p2);
    {
        LONG before = ls->starts;
        IUnknown *u = NULL;
        hr = CoGetClassObject(&CLSID_LS_MULTI, CLSCTX_LOCAL_SERVER, NULL, &IID_IClassFactory, (void **)&cf);
        printf("ls classobject hr=%08lx started=%ld kind=%s", (unsigned long)hr, ls->starts - before, cf ? (*(void ***)cf == factory_vt ? "obj" : "proxy") : "null");
        if (cf) {
            hr = IClassFactory_CreateInstance(cf, NULL, &IID_IUnknown, (void **)&u);
            printf(" create=%08lx", (unsigned long)hr);
            if (u) IUnknown_Release(u);
            printf(" lock=%08lx", (unsigned long)IClassFactory_LockServer(cf, TRUE));
            IClassFactory_LockServer(cf, FALSE);
            printf(" release=%lu", IClassFactory_Release(cf));
        }
        printf("\n");
    }
    /* Registered by a running process COM did not start. */
    sprintf(cmd, "\"%s\" ls-server multi2", self);
    ResetEvent(ls_registered);
    if (CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("ls running wait=%d", WaitForSingleObject(ls_registered, 10000) == WAIT_OBJECT_0);
        ls_last_server();
        printf("\n");
        p3 = ls_activate("running", &CLSID_LS_MULTI2, CLSCTX_LOCAL_SERVER);
        printf("\n");
        /* That process dies: its object's calls, and the class again. */
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 10000);
        if (p3) {
            CLSID c;
            printf("ls death call=%08lx\n", (unsigned long)IPersist_GetClassID(p3, &c));
            IPersist_Release(p3);
        }
        p3 = ls_activate("after-death", &CLSID_LS_MULTI2, CLSCTX_LOCAL_SERVER);
        printf("\n");
        if (p3) IPersist_Release(p3);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    /* REGCLS_SINGLEUSE: one activation each. */
    p3 = ls_activate("single-first", &CLSID_LS_SINGLE, CLSCTX_LOCAL_SERVER);
    printf("\n");
    p4 = ls_activate("single-second", &CLSID_LS_SINGLE, CLSCTX_LOCAL_SERVER);
    printf("\n");
    if (p3) IPersist_Release(p3);
    if (p4) IPersist_Release(p4);
    /* REGCLS_SUSPENDED, resumed after a second. */
    p4 = ls_activate("suspended", &CLSID_LS_SUSP, CLSCTX_LOCAL_SERVER);
    if (ls->starts > 0) printf(" resume=%08lx", (unsigned long)ls->resumehr[ls->starts - 1]);
    printf("\n");
    if (p4) IPersist_Release(p4);
    /* The multi server revokes its class: started again. */
    if (multi_pid) {
        char name[64];
        HANDLE e;
        ls_command_name(multi_pid, name);
        e = OpenEventA(EVENT_ALL_ACCESS, FALSE, name);
        ls->command = 1;
        if (e) {
            SetEvent(e);
            WaitForSingleObject(ls_registered, 10000);
            CloseHandle(e);
        }
        printf("ls revoke hr=%08lx", (unsigned long)ls->command_hr);
        if (p1) {
            CLSID c;
            ls->ran_pid = 0;
            hr = IPersist_GetClassID(p1, &c);
            printf(" old-call=%08lx served=%s", (unsigned long)hr, ls_who(ls->ran_pid));
        }
        printf("\n");
        p5 = ls_activate("after-revoke", &CLSID_LS_MULTI, CLSCTX_LOCAL_SERVER);
        printf("\n");
        if (p5) IPersist_Release(p5);
    }
    if (p1) IPersist_Release(p1);
    p5 = ls_activate("unquoted", &CLSID_LS_UNQ, CLSCTX_LOCAL_SERVER);
    ls_last_server();
    printf("\n");
    if (p5) IPersist_Release(p5);
    /* A server whose CoReleaseServerProcess reached 0 after it registered. */
    p5 = ls_activate("stopped", &CLSID_LS_STOP, CLSCTX_LOCAL_SERVER);
    if (ls->starts > 0) printf(" counts=%lx", (unsigned long)ls->resumehr[ls->starts - 1]);
    printf("\n");
    if (p5) IPersist_Release(p5);
    p5 = ls_activate("stopped-again", &CLSID_LS_STOP, CLSCTX_LOCAL_SERVER);
    printf("\n");
    if (p5) IPersist_Release(p5);
    /* A class served by a service that is not there. */
    p5 = ls_activate("service", &CLSID_LS_SVC, CLSCTX_LOCAL_SERVER);
    printf("\n");
    if (p5) IPersist_Release(p5);
    p5 = ls_activate("service-and-server", &CLSID_LS_SVC2, CLSCTX_LOCAL_SERVER);
    printf("\n");
    if (p5) IPersist_Release(p5);
    /* A server that runs and never registers. */
    {
        DWORD t0 = GetTickCount();
        p5 = ls_activate("idle", &CLSID_LS_IDLE, CLSCTX_LOCAL_SERVER);
        printf(" seconds=%lu\n", (GetTickCount() - t0 + 500) / 1000);
        if (p5) IPersist_Release(p5);
    }
    /* A server that ends before it registers. */
    {
        DWORD t0 = GetTickCount();
        p5 = ls_activate("exit", &CLSID_LS_EXIT, CLSCTX_LOCAL_SERVER);
        printf(" seconds=%lu\n", (GetTickCount() - t0 + 500) / 1000);
    }
    if (p5) IPersist_Release(p5);
    /* This process's own registrations. */
    {
        static const DWORD flavours[] = {REGCLS_MULTIPLEUSE, REGCLS_MULTI_SEPARATE, REGCLS_SINGLEUSE};
        static const char *names[] = {"multiple", "separate", "single"};
        int f;
        for (f = 0; f < 3; f++) {
            IUnknown *got = NULL;
            hr = CoRegisterClassObject(&CLSID_LS_SELF, (IUnknown *)&factory, CLSCTX_LOCAL_SERVER, flavours[f], &cookie);
            printf("ls self-%s register=%08lx", names[f], (unsigned long)hr);
            hr = CoGetClassObject(&CLSID_LS_SELF, CLSCTX_INPROC_SERVER, NULL, &IID_IUnknown, (void **)&got);
            printf(" inproc=%08lx same=%d", (unsigned long)hr, got == (IUnknown *)&factory);
            if (got) IUnknown_Release(got);
            p5 = ls_activate("", &CLSID_LS_SELF, CLSCTX_LOCAL_SERVER);
            if (p5) IPersist_Release(p5);
            p5 = ls_activate("", &CLSID_LS_SELF, CLSCTX_LOCAL_SERVER);
            if (p5) IPersist_Release(p5);
            hr = CoRegisterClassObject(&CLSID_LS_SELF, (IUnknown *)&factory, CLSCTX_LOCAL_SERVER, flavours[f], &cookie2);
            printf(" twice=%08lx", (unsigned long)hr);
            if (SUCCEEDED(hr)) CoRevokeClassObject(cookie2);
            hr = CoRevokeClassObject(cookie);
            printf(" revoke=%08lx", (unsigned long)hr);
            hr = CoRevokeClassObject(cookie);
            printf(" revoke-again=%08lx\n", (unsigned long)hr);
        }
        hr = CoRegisterClassObject(&CLSID_LS_SELF, (IUnknown *)&factory, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie);
        printf("ls self-inproc register=%08lx", (unsigned long)hr);
        p5 = ls_activate("", &CLSID_LS_SELF, CLSCTX_LOCAL_SERVER);
        if (p5) IPersist_Release(p5);
        CoRevokeClassObject(cookie);
        printf(" revoke-unknown=%08lx", (unsigned long)CoRevokeClassObject(0x7FFF1793));
        {
            ULONG a1 = CoAddRefServerProcess(), a2 = CoAddRefServerProcess(), r1 = CoReleaseServerProcess(), r2 = CoReleaseServerProcess();
            printf(" addref=%lu,%lu release=%lu,%lu\n", a1, a2, r1, r2);
        }
    }
    SetEvent(ls_quit);
    Sleep(500);
    ls_unregister(&CLSID_LS_MULTI);
    ls_unregister(&CLSID_LS_MULTI2);
    ls_unregister(&CLSID_LS_SINGLE);
    ls_unregister(&CLSID_LS_SUSP);
    ls_unregister(&CLSID_LS_EXIT);
    ls_unregister(&CLSID_LS_MISSING);
    ls_unregister(&CLSID_LS_EMPTY);
    ls_unregister(&CLSID_LS_UNQ);
    ls_unregister(&CLSID_LS_STOP);
    ls_unregister(&CLSID_LS_IDLE);
    ls_unregister(&CLSID_LS_SVC);
    ls_unregister(&CLSID_LS_SVC2);
    {
        WCHAR key[160], g[40];
        StringFromGUID2(&APPID_LS_SVC, g, 40);
        swprintf(key, 160, L"Software\\Classes\\AppID\\%s", g);
        RegDeleteTreeW(ls_root, key);
    }
    printf("ls servers=%ld\n", ls->starts);
    {
        LONG i;
        for (i = 0; i < ls->starts && i < 16; i++) {
            const char *tail = strstr(ls->line[i], "ls-server");
            char *dir = ls->cwd[i], *at = strstr(ls->cwd[i], "\\bin");
            printf("ls server s%ld line=[%s] reg=%08lx served=%ld cwd=[%s]\n", i, tail ? tail : "?", (unsigned long)ls->reghr[i], ls->served[i],
                   _strnicmp(dir, "C:\\Windows", 10) == 0 ? dir : at ? "PROBE-DIR" : strstr(dir, "windows-oracle") ? "PROBE-CWD" : "other");
        }
    }
}

/* -- rot (#1794) -- */

static void rprintf(const char *f, ...) {
    va_list a;
    int n;
    va_start(a, f);
    n = _vsnprintf(ls->rot + ls->rotlen, sizeof ls->rot - 1 - (size_t)ls->rotlen, f, a);
    va_end(a);
    if (n > 0) ls->rotlen += n;
}

static void pump_wait(HANDLE h, DWORD ms) {
    DWORD t0 = GetTickCount();
    for (;;) {
        MSG msg;
        DWORD w = MsgWaitForMultipleObjects(1, &h, FALSE, 500, QS_ALLINPUT);
        if (w == WAIT_OBJECT_0 || GetTickCount() - t0 > ms) return;
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
    }
}

/* The entries of the table that are the probe's, in its order, as
 * "name:mksys" (the others counted). */
static void rot_enum(IRunningObjectTable *rot, void (*out)(const char *, ...)) {
    IEnumMoniker *e = NULL;
    IMoniker *m;
    IBindCtx *bc = NULL;
    ULONG got;
    int others = 0;
    HRESULT hr = IRunningObjectTable_EnumRunning(rot, &e);
    out(" enum=%08lx [", (unsigned long)hr);
    CreateBindCtx(0, &bc);
    while (e && IEnumMoniker_Next(e, 1, &m, &got) == S_OK) {
        LPOLESTR name = NULL;
        DWORD sys = 0;
        IMoniker_GetDisplayName(m, bc, NULL, &name);
        IMoniker_IsSystemMoniker(m, &sys);
        if (name && (wcsstr(name, L"1794") || wcsstr(name, L"Sheet1") || wcsstr(name, L"Rot"))) out("%S:%lu;", name, (unsigned long)sys);
        else others++;
        if (name) CoTaskMemFree(name);
        IMoniker_Release(m);
    }
    out("] others=%d", others);
    if (e) IEnumMoniker_Release(e);
    if (bc) IBindCtx_Release(bc);
}
static void rot_print(const char *f, ...) {
    va_list a;
    va_start(a, f);
    vprintf(f, a);
    va_end(a);
}

static void rot_monikers(IMoniker **file, IMoniker **upper, IMoniker **item, IMoniker **comp, IMoniker **cls) {
    CreateFileMoniker(L"C:\\Rot1794\\Doc.txt", file);
    CreateFileMoniker(L"c:\\rot1794\\DOC.TXT", upper);
    CreateItemMoniker(L"!", L"Sheet1", item);
    CreateGenericComposite(*file, *item, comp);
    CreateClassMoniker(&CLSID_ROT1794, cls);
}

static const char *rot_call(IUnknown *u) {
    IPersist *p = NULL;
    CLSID c;
    if (!u || FAILED(IUnknown_QueryInterface(u, &IID_IPersist, (void **)&p))) return "noiface";
    ls->ran_pid = 0;
    IPersist_GetClassID(p, &c);
    IPersist_Release(p);
    return ls->ran_pid == 0 ? "none" : ls->ran_pid == GetCurrentProcessId() ? "self" : ls->ran_pid == ls->parent_pid ? "parent" : "other";
}

static int rot_child(void) {
    IRunningObjectTable *rot = NULL;
    IMoniker *file, *upper, *item, *comp, *cls, *mine = NULL;
    IUnknown *u = NULL;
    IBindCtx *bc = NULL;
    FILETIME ft = {0};
    HRESULT hr;
    DWORD cookie = 0;
    Obj *c;
    HANDLE told, ask;
    if (!ls_open(0)) return 2;
    told = OpenEventA(EVENT_ALL_ACCESS, FALSE, "Local\\com1794t");
    ask = OpenEventA(EVENT_ALL_ACCESS, FALSE, "Local\\com1794a");
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    hr = GetRunningObjectTable(0, &rot);
    rot_monikers(&file, &upper, &item, &comp, &cls);
    rprintf("rot child table=%08lx", (unsigned long)hr);
    rprintf(" running-file=%08lx running-upper=%08lx running-item=%08lx running-comp=%08lx running-class=%08lx", (unsigned long)IRunningObjectTable_IsRunning(rot, file),
            (unsigned long)IRunningObjectTable_IsRunning(rot, upper), (unsigned long)IRunningObjectTable_IsRunning(rot, item),
            (unsigned long)IRunningObjectTable_IsRunning(rot, comp), (unsigned long)IRunningObjectTable_IsRunning(rot, cls));
    hr = IRunningObjectTable_GetObject(rot, upper, &u);
    rprintf(" get=%08lx call=%s", (unsigned long)hr, rot_call(u));
    if (u) IUnknown_Release(u), u = NULL;
    hr = IRunningObjectTable_GetObject(rot, comp, &u);
    rprintf(" get-comp=%08lx call=%s", (unsigned long)hr, rot_call(u));
    if (u) IUnknown_Release(u), u = NULL;
    hr = IRunningObjectTable_GetObject(rot, cls, &u);
    rprintf(" get-class=%08lx call=%s", (unsigned long)hr, rot_call(u));
    if (u) IUnknown_Release(u), u = NULL;
    hr = IRunningObjectTable_GetTimeOfLastChange(rot, file, &ft);
    rprintf(" time=%08lx %08lx%08lx", (unsigned long)hr, ft.dwHighDateTime, ft.dwLowDateTime);
    rprintf("\nrot child");
    rot_enum(rot, rprintf);
    hr = GetActiveObject(&CLSID_ACTIVE1794, NULL, &u);
    rprintf(" active=%08lx call=%s", (unsigned long)hr, rot_call(u));
    if (u) IUnknown_Release(u), u = NULL;
    CreateBindCtx(0, &bc);
    hr = IMoniker_BindToObject(upper, bc, NULL, &IID_IPersist, (void **)&u);
    rprintf(" bind=%08lx call=%s", (unsigned long)hr, rot_call(u));
    if (u) IUnknown_Release(u), u = NULL;
    hr = IMoniker_IsRunning(upper, bc, NULL, NULL);
    rprintf(" mk-running=%08lx", (unsigned long)hr);
    rprintf(" revoke-parents=%08lx", (unsigned long)IRunningObjectTable_Revoke(rot, ls->rot_cookie));
    c = obj_new();
    c->hook = ls_hook;
    CreateFileMoniker(L"C:\\Rot1794\\Child.txt", &mine);
    hr = IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, (IUnknown *)&c->persist, mine, &cookie);
    rprintf(" register=%08lx\n", (unsigned long)hr);
    SetEvent(told);
    pump_wait(ask, 30000);
    ExitProcess(0);
    return 0;
}

static void rot_round(void) {
    IRunningObjectTable *rot = NULL;
    IMoniker *file, *upper, *item, *comp, *cls, *child = NULL;
    IUnknown *u = NULL;
    Obj *a = obj_new(), *b = obj_new();
    DWORD c1 = 0, c2 = 0, c3 = 0, c4 = 0, c5 = 0, c6 = 0, c7 = 0, act = 0;
    LONG r0;
    HRESULT hr;
    FILETIME ft = {0x12345678, 0x01D01794}, got = {0};
    char self[MAX_PATH], cmd[2 * MAX_PATH];
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    HANDLE told, ask;
    if (!ls_open(1)) {
        printf("rot no-mapping\n");
        return;
    }
    a->hook = ls_hook;
    b->hook = ls_hook;
    ls->parent_pid = GetCurrentProcessId();
    ls->rotlen = 0;
    told = CreateEventA(NULL, FALSE, FALSE, "Local\\com1794t");
    ask = CreateEventA(NULL, FALSE, FALSE, "Local\\com1794a");
    hr = GetRunningObjectTable(0, &rot);
    rot_monikers(&file, &upper, &item, &comp, &cls);
    r0 = a->refs;
    printf("rot table=%08lx", (unsigned long)hr);
    hr = IRunningObjectTable_Register(rot, 0, (IUnknown *)&a->persist, file, &c1);
    printf(" weak=%08lx refs=%+ld", (unsigned long)hr, a->refs - r0);
    hr = IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, (IUnknown *)&a->persist, upper, &c2);
    printf(" again=%08lx refs=%+ld distinct=%d", (unsigned long)hr, a->refs - r0, c1 != c2);
    hr = IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE | ROTFLAGS_ALLOWANYCLIENT, (IUnknown *)&b->persist, item, &c3);
    printf(" anyclient=%08lx cookie=%d", (unsigned long)hr, c3 != 0);
    if (SUCCEEDED(hr)) IRunningObjectTable_Revoke(rot, c3);
    printf(" comp=%08lx", (unsigned long)IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, (IUnknown *)&b->persist, comp, &c4));
    printf(" class=%08lx", (unsigned long)IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, (IUnknown *)&b->persist, cls, &c5));
    printf(" item=%08lx", (unsigned long)IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, (IUnknown *)&b->persist, item, &c6));
    printf(" null=%08lx", (unsigned long)IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, NULL, item, &c7));
    printf(" note=%08lx", (unsigned long)IRunningObjectTable_NoteChangeTime(rot, c1, &ft));
    hr = IRunningObjectTable_GetTimeOfLastChange(rot, upper, &got);
    printf(" time=%08lx same=%d", (unsigned long)hr, got.dwLowDateTime == ft.dwLowDateTime && got.dwHighDateTime == ft.dwHighDateTime);
    got.dwLowDateTime = got.dwHighDateTime = 0;
    hr = IRunningObjectTable_GetTimeOfLastChange(rot, comp, &got);
    printf(" time-unnoted=%08lx set=%d", (unsigned long)hr, got.dwHighDateTime != 0);
    printf(" note-bad=%08lx revoke-bad=%08lx", (unsigned long)IRunningObjectTable_NoteChangeTime(rot, 0x1794, &ft), (unsigned long)IRunningObjectTable_Revoke(rot, 0x1794));
    hr = RegisterActiveObject((IUnknown *)&a->persist, &CLSID_ACTIVE1794, ACTIVEOBJECT_STRONG, &act);
    printf(" active=%08lx refs=%+ld", (unsigned long)hr, a->refs - r0);
    hr = GetActiveObject(&CLSID_ACTIVE1794, NULL, &u);
    printf(" get-active=%08lx same=%d\n", (unsigned long)hr, u == (IUnknown *)&a->persist);
    if (u) IUnknown_Release(u), u = NULL;
    printf(" refs-b=%+ld\n", b->refs - 1);
    printf("rot self");
    rot_enum(rot, rot_print);
    hr = IRunningObjectTable_GetObject(rot, upper, &u);
    printf(" get=%08lx same=%d\n", (unsigned long)hr, u == (IUnknown *)&a->persist);
    if (u) IUnknown_Release(u), u = NULL;
    ls->rot_cookie = c1;
    GetModuleFileNameA(NULL, self, sizeof self);
    sprintf(cmd, "\"%s\" rot-child", self);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("rot no-child %lu\n", GetLastError());
        return;
    }
    pump_wait(told, 30000);
    printf("%s", ls->rot);
    printf("rot after-child running-file=%08lx", (unsigned long)IRunningObjectTable_IsRunning(rot, file));
    CreateFileMoniker(L"C:\\Rot1794\\Child.txt", &child);
    printf(" running-childs=%08lx", (unsigned long)IRunningObjectTable_IsRunning(rot, child));
    hr = IRunningObjectTable_GetObject(rot, child, &u);
    printf(" get-childs=%08lx call=%s\n", (unsigned long)hr, rot_call(u));
    if (u) IUnknown_Release(u), u = NULL;
    /* The child ends without revoking its entry. */
    SetEvent(ask);
    WaitForSingleObject(pi.hProcess, 10000);
    {
        DWORD t0 = GetTickCount(), took = 0;
        HRESULT first = IRunningObjectTable_IsRunning(rot, child), now = first;
        hr = IRunningObjectTable_GetObject(rot, child, &u);
        printf("rot death running=%08lx get=%08lx", (unsigned long)first, (unsigned long)hr);
        if (u) IUnknown_Release(u), u = NULL;
        while (now == S_OK && (took = GetTickCount() - t0) < 20000) {
            Sleep(100);
            now = IRunningObjectTable_IsRunning(rot, child);
        }
        printf(" later=%08lx gone-after=%s", (unsigned long)now, first != S_OK ? "at-once" : ls_took(took));
        rot_enum(rot, rot_print);
        printf("\n");
    }
    printf("rot revoke");
    printf(" %08lx", (unsigned long)IRunningObjectTable_Revoke(rot, c1));
    printf(" %08lx", (unsigned long)IRunningObjectTable_Revoke(rot, c2));
    printf(" %08lx", (unsigned long)IRunningObjectTable_Revoke(rot, c4));
    printf(" %08lx", (unsigned long)IRunningObjectTable_Revoke(rot, c5));
    printf(" %08lx", (unsigned long)IRunningObjectTable_Revoke(rot, c6));
    printf(" again=%08lx", (unsigned long)IRunningObjectTable_Revoke(rot, c1));
    printf(" refs-b=%+ld", b->refs - 1);
    printf(" running-file=%08lx", (unsigned long)IRunningObjectTable_IsRunning(rot, file));
    hr = RevokeActiveObject(act, NULL);
    printf(" revoke-active=%08lx", (unsigned long)hr);
    hr = GetActiveObject(&CLSID_ACTIVE1794, NULL, &u);
    printf(" get-active=%08lx refs=%+ld\n", (unsigned long)hr, a->refs - r0);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    /* EnumRunning's order: items, files and classes registered in turn. */
    {
        DWORD cookies[12];
        WCHAR text[64];
        int i;
        for (i = 0; i < 12; i++) {
            IMoniker *m = NULL;
            GUID g = CLSID_ROT1794;
            g.Data4[7] = (BYTE)(0x10 + i);
            swprintf(text, 64, i % 3 == 0 ? L"Rot1794Item%d" : L"C:\\Rot1794\\File%d.txt", i);
            if (i % 3 == 0) CreateItemMoniker(L"!", text, &m);
            else if (i % 3 == 1) CreateFileMoniker(text, &m);
            else CreateClassMoniker(&g, &m);
            cookies[i] = 0;
            IRunningObjectTable_Register(rot, ROTFLAGS_REGISTRATIONKEEPSALIVE, (IUnknown *)&b->persist, m, &cookies[i]);
            IMoniker_Release(m);
        }
        printf("rot order");
        rot_enum(rot, rot_print);
        printf(" refs-b=%+ld\n", b->refs - 1);
        for (i = 0; i < 12; i++) IRunningObjectTable_Revoke(rot, cookies[i]);
    }
}

static DWORD WINAPI watchdog(void *p) {
    Sleep(360000);
    printf("watchdog\n");
    ExitProcess(3);
    return 0;
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    if (argc > 2 && !strcmp(argv[1], "ls-server")) return ls_server(argv[2]);
    if (argc > 1 && !strcmp(argv[1], "rot-child")) return rot_child();
    if (argc > 2 && !strcmp(argv[1], "xp-child")) {
        CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
        return xp_child(argv[2]);
    }
    printf("ptr %u\n", (unsigned)sizeof(void *));
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (argc > 1 && !strcmp(argv[1], "ini")) {
        ini_round();
        CoUninitialize();
        printf("done\n");
        return 0;
    }
    if (argc > 1 && (!strcmp(argv[1], "ls") || !strcmp(argv[1], "rot"))) {
        if (!strcmp(argv[1], "ls")) ls_round();
        else rot_round();
        CoUninitialize();
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "xp")) {
        xp_round(argc > 2 ? argv[2] : NULL);
        CoUninitialize();
        printf("done\n");
        return 0;
    }
    ps_round();
    x_case("sta-sta", COINIT_APARTMENTTHREADED, COINIT_APARTMENTTHREADED);
    x_case("sta-mta", COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED);
    x_case("mta-sta", COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED);
    x_case("mta-mta", COINIT_MULTITHREADED, COINIT_MULTITHREADED);
    wait_round();
    pump_round();
    dead_round();
    git_round();
    ctx_round();
    tlb_round();
    arg_round();
    sec_round();
    mta_round();
    cbk_round();
    ini_round();
    xp_round(NULL);
    ls_round();
    rot_round();
    CoUninitialize();
    printf("done\n");
    return 0;
}
