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
 *           type library's.
 *
 *   cl /nologo /W3 /MT com1622.c
 *   com1622.exe > com1622.txt
 */
#define COBJMACROS
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <objbase.h>
#include <ole2.h>
#include <oleauto.h>
#include <stdio.h>
#include <string.h>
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
        if (a->kind == COINIT_APARTMENTTHREADED) pump_until_quit(a);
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
static DWORD WINAPI run_main(void *p) {
    Run *r = (Run *)p;
    CoInitializeEx(NULL, r->kind);
    caller_tid = GetCurrentThreadId();
    r->fn(r->arg);
    CoUninitialize();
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
        printf("pump %s unmarshal hr=%08lx\n", apt_name(t), (unsigned long)hr);
        return;
    }
    got_sent = got_posted = got_preposted = 0;
    sent_ok = 0;
    sent_result = 0;
    a->obj->hook = hook_send;
    PostMessageW(caller_hwnd, WM_APP + 3, 0, 0);
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf("pump %s messages hr=%08lx sent=%d sent-ok=%d sent-result=%lx posted=%d preposted=%d", apt_name(t), (unsigned long)hr, got_sent, sent_ok,
           (unsigned long)sent_result, got_posted, got_preposted);
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
    printf(" posted-later=%d preposted-later=%d\n", got_posted, got_preposted);

    /* A call back into this apartment from the object's. */
    cb_obj = obj_new();
    hr = CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&cb_obj->persist, &cb_stream);
    a->obj->hook = hook_callback;
    cb_hr = E_FAIL;
    hr = IPersist_GetClassID((IPersist *)p, &c);
    printf("pump %s callback hr=%08lx unmarshal=%08lx ran=%s apt=%s refs=%ld\n", apt_name(t), (unsigned long)hr, (unsigned long)cb_hr, who(cb_obj->ran_on),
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

static DWORD WINAPI watchdog(void *p) {
    Sleep(150000);
    printf("watchdog\n");
    ExitProcess(3);
    return 0;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    printf("ptr %u\n", (unsigned)sizeof(void *));
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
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
    CoUninitialize();
    printf("done\n");
    return 0;
}
