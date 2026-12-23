/* What OLE32 answers for the OLE object functions (#1624) and the
 * monikers (#1623):
 *
 *   reg     OleRegGetUserType, OleRegGetMiscStatus, OleRegEnumVerbs and
 *           OleRegEnumFormatEtc of a class the probe registers (and one
 *           with only its name, one not registered);
 *   stg     ReadClassStg/WriteClassStg, ReadClassStm/WriteClassStm,
 *           WriteFmtUserTypeStg/ReadFmtUserTypeStg, GetConvertStg/
 *           SetConvertStg, OleDoAutoConvert: the streams they write;
 *   obj     OleCreate(Ex) of an in-process class (the probe's class object,
 *           CoRegisterClassObject): the calls the object and the client
 *           site get, in order; OleSave, OleLoad, OleSaveToStream,
 *           OleLoadFromStream; OleSetContainedObject, OleNoteObjectVisible,
 *           OleLockRunning; OleQueryCreateFromData/OleQueryLinkFromData of
 *           data objects offering formats; OleCreateFromData, ...FromFile,
 *           ...Link* failures;
 *   treat   CoTreatAsClass, CoGetTreatAsClass;
 *   mk      class, item, anti, pointer and generic composite monikers:
 *           display names, kinds, class IDs, hashes, equality, Reduce,
 *           Inverse, ComposeWith, CreateGenericComposite, Enum, Save and
 *           Load, BindToObject (a class object, an item container),
 *           MkParseDisplayName(Ex), CoGetObject, BindMoniker.
 *
 *   cl /nologo /W3 /MT ole1624.c
 *   ole1624.exe > ole1624.txt
 */
#define COBJMACROS
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <objbase.h>
#include <ole2.h>
#include <ocidl.h>
#include <urlmon.h>
#include <stdio.h>
#include <stdarg.h>
#include <string.h>
#include <stddef.h>
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "uuid.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "urlmon.lib")

/* {16241624-1624-1624-1624-162416241601} and ...02 (registered), ...99 (not). */
static const CLSID CLSID_P1 = {0x16241624, 0x1624, 0x1624, {0x16, 0x24, 0x16, 0x24, 0x16, 0x24, 0x16, 0x01}};
static const CLSID CLSID_P2 = {0x16241624, 0x1624, 0x1624, {0x16, 0x24, 0x16, 0x24, 0x16, 0x24, 0x16, 0x02}};
static const CLSID CLSID_P3 = {0x16241624, 0x1624, 0x1624, {0x16, 0x24, 0x16, 0x24, 0x16, 0x24, 0x16, 0x03}};
static const CLSID CLSID_PX = {0x16241624, 0x1624, 0x1624, {0x16, 0x24, 0x16, 0x24, 0x16, 0x24, 0x16, 0x99}};
#define P1_TEXT L"{16241624-1624-1624-1624-162416241601}"
#define P2_TEXT L"{16241624-1624-1624-1624-162416241602}"
#define P3_TEXT L"{16241624-1624-1624-1624-162416241603}"

static void hex(const void *p, size_t n) {
    const unsigned char *b = (const unsigned char *)p;
    size_t i;
    for (i = 0; i < n; i++) printf("%02x", b[i]);
}

static void pguid(const GUID *g) {
    WCHAR text[64];
    StringFromGUID2(g, text, 64);
    printf("%ls", text);
}

/* ----------------------------------------------------------------- log */

static char g_log[32768];
static size_t g_len;

static void L(const char *fmt, ...) {
    va_list ap;
    if (g_len > sizeof g_log - 512) return;
    if (g_len) g_log[g_len++] = ';';
    va_start(ap, fmt);
    g_len += vsprintf(g_log + g_len, fmt, ap);
    va_end(ap);
}

static void flushlog(void) {
    printf(" log=%s\n", g_len ? g_log : "-");
    g_len = 0;
    g_log[0] = 0;
}

static const struct { const IID *iid; const char *name; } known[] = {
    {&IID_IUnknown, "IUnknown"}, {&IID_IOleObject, "IOleObject"}, {&IID_IPersistStorage, "IPersistStorage"},
    {&IID_IPersistStream, "IPersistStream"}, {&IID_IPersistStreamInit, "IPersistStreamInit"}, {&IID_IPersist, "IPersist"},
    {&IID_IDataObject, "IDataObject"}, {&IID_IRunnableObject, "IRunnableObject"}, {&IID_IOleCache, "IOleCache"},
    {&IID_IOleCache2, "IOleCache2"}, {&IID_IOleCacheControl, "IOleCacheControl"}, {&IID_IViewObject, "IViewObject"},
    {&IID_IViewObject2, "IViewObject2"}, {&IID_IOleItemContainer, "IOleItemContainer"}, {&IID_IOleContainer, "IOleContainer"},
    {&IID_IParseDisplayName, "IParseDisplayName"}, {&IID_IClassFactory, "IClassFactory"}, {&IID_IClassFactory2, "IClassFactory2"},
    {&IID_IClassActivator, "IClassActivator"}, {&IID_IMarshal, "IMarshal"}, {&IID_IStdMarshalInfo, "IStdMarshalInfo"},
    {&IID_IExternalConnection, "IExternalConnection"}, {&IID_IOleLink, "IOleLink"}, {&IID_IOleInPlaceObject, "IOleInPlaceObject"},
    {&IID_IOleClientSite, "IOleClientSite"}, {&IID_IAdviseSink, "IAdviseSink"}, {&IID_IMoniker, "IMoniker"},
    {&IID_IOleWindow, "IOleWindow"}, {&IID_INoMarshal, "INoMarshal"}, {&IID_IAgileObject, "IAgileObject"},
    {&IID_IOleInPlaceSite, "IOleInPlaceSite"}, {&IID_IDispatch, "IDispatch"}, {&IID_IProvideClassInfo, "IProvideClassInfo"},
    {&IID_IConnectionPointContainer, "IConnectionPointContainer"}, {&IID_IOleControl, "IOleControl"},
    {&IID_IQuickActivate, "IQuickActivate"}, {&IID_IAdviseSink2, "IAdviseSink2"}, {&IID_IBindCtx, "IBindCtx"},
    {&IID_IEnumFORMATETC, "IEnumFORMATETC"}, {&IID_IStorage, "IStorage"}, {&IID_IStream, "IStream"},
    {&IID_IRunningObjectTable, "IRunningObjectTable"}, {&IID_IClientSecurity, "IClientSecurity"},
    {&IID_IMultiQI, "IMultiQI"}, {&IID_ICallFactory, "ICallFactory"},
};

static const char *iidname(REFIID riid) {
    static char other[8][48];
    static int next;
    WCHAR text[64];
    size_t i;
    for (i = 0; i < sizeof known / sizeof known[0]; i++)
        if (IsEqualIID(riid, known[i].iid)) return known[i].name;
    StringFromGUID2(riid, text, 64);
    next = (next + 1) % 8;
    sprintf(other[next], "%ls", text);
    return other[next];
}

/* -------------------------------------------------------------- objects */

/* A probe object: many interfaces, each call logged, QueryInterface
 * answering per its `full` flag (0: IUnknown only). */
typedef struct Obj {
    IOleObject ole;
    IPersistStorage ps;
    IPersistStream pstm;
    IDataObject data;
    IRunnableObject run;
    IOleItemContainer cont;
    IOleCache cache;
    LONG refs;
    int id;
    int full;
    IOleClientSite *site;
} Obj;

static Obj *objs[64];
static int nobjs;
static DWORD g_misc;

#define OF(p, member) ((Obj *)((char *)(p) - offsetof(Obj, member)))

static IOleClientSite g_site_iface;
static IClassFactory g_factory1, g_factory2, g_factory3;

static const char *who(const void *p) {
    static char text[8][32];
    static int next;
    int i;
    if (!p) return "null";
    if (p == &g_site_iface) return "site";
    if (p == &g_factory1) return "factory1";
    if (p == &g_factory2) return "factory2";
    if (p == &g_factory3) return "factory3";
    for (i = 0; i < nobjs; i++) {
        const char *b = (const char *)objs[i];
        if ((const char *)p >= b && (const char *)p < b + sizeof(Obj)) {
            size_t off = (const char *)p - b;
            const char *f = off == offsetof(Obj, ole) ? "ole" : off == offsetof(Obj, ps) ? "ps" : off == offsetof(Obj, pstm) ? "pstm"
                          : off == offsetof(Obj, data) ? "data" : off == offsetof(Obj, run) ? "run" : off == offsetof(Obj, cont) ? "cont" : "?";
            next = (next + 1) % 8;
            sprintf(text[next], "obj%d.%s", objs[i]->id, f);
            return text[next];
        }
    }
    return "other";
}

static HRESULT obj_qi(Obj *o, REFIID riid, void **out) {
    L("%s:QI(%s)", who(&o->ole), iidname(riid));
    *out = NULL;
    if (IsEqualIID(riid, &IID_IUnknown)) *out = &o->ole;
    else if (o->full) {
        if (IsEqualIID(riid, &IID_IOleObject)) *out = &o->ole;
        else if (IsEqualIID(riid, &IID_IPersistStorage) || IsEqualIID(riid, &IID_IPersist)) *out = &o->ps;
        else if (IsEqualIID(riid, &IID_IPersistStream)) *out = &o->pstm;
        else if (IsEqualIID(riid, &IID_IDataObject)) *out = &o->data;
        else if (IsEqualIID(riid, &IID_IRunnableObject)) *out = &o->run;
        else if (IsEqualIID(riid, &IID_IOleItemContainer) || IsEqualIID(riid, &IID_IOleContainer) || IsEqualIID(riid, &IID_IParseDisplayName)) *out = &o->cont;
        else if (o->full == 2 && IsEqualIID(riid, &IID_IOleCache)) *out = &o->cache;
    }
    if (!*out) return E_NOINTERFACE;
    o->refs++;
    return S_OK;
}
static ULONG obj_addref(Obj *o) { return ++o->refs; }
static ULONG obj_release(Obj *o) { return --o->refs; }

#define UNK(prefix, T, member)                                                                                         \
    static HRESULT STDMETHODCALLTYPE prefix##_QI(T *This, REFIID riid, void **out) { return obj_qi(OF(This, member), riid, out); } \
    static ULONG STDMETHODCALLTYPE prefix##_AddRef(T *This) { return obj_addref(OF(This, member)); }                    \
    static ULONG STDMETHODCALLTYPE prefix##_Release(T *This) { return obj_release(OF(This, member)); }

UNK(oo, IOleObject, ole)
UNK(ops, IPersistStorage, ps)
UNK(opm, IPersistStream, pstm)
UNK(odo, IDataObject, data)
UNK(oro, IRunnableObject, run)
UNK(oic, IOleItemContainer, cont)
UNK(occ, IOleCache, cache)

#define ID(This, member) OF(This, member)->id

/* IOleObject */
static HRESULT STDMETHODCALLTYPE oo_SetClientSite(IOleObject *This, IOleClientSite *site) {
    L("obj%d:SetClientSite(%s)", ID(This, ole), who(site));
    if (site) IOleClientSite_AddRef(site);
    OF(This, ole)->site = site;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE oo_GetClientSite(IOleObject *This, IOleClientSite **site) {
    L("obj%d:GetClientSite", ID(This, ole));
    *site = OF(This, ole)->site;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE oo_SetHostNames(IOleObject *This, LPCOLESTR app, LPCOLESTR obj) {
    L("obj%d:SetHostNames(%ls,%ls)", ID(This, ole), app ? app : L"(null)", obj ? obj : L"(null)");
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE oo_Close(IOleObject *This, DWORD save) { L("obj%d:Close(%lu)", ID(This, ole), save); return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_SetMoniker(IOleObject *This, DWORD which, IMoniker *mk) { L("obj%d:SetMoniker(%lu,%s)", ID(This, ole), which, mk ? "mk" : "null"); return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_GetMoniker(IOleObject *This, DWORD assign, DWORD which, IMoniker **mk) {
    L("obj%d:GetMoniker(%lu,%lu)", ID(This, ole), assign, which);
    *mk = NULL;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE oo_InitFromData(IOleObject *This, IDataObject *d, BOOL creation, DWORD reserved) {
    L("obj%d:InitFromData(%s,%d)", ID(This, ole), who(d), creation);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE oo_GetClipboardData(IOleObject *This, DWORD reserved, IDataObject **d) { L("obj%d:GetClipboardData", ID(This, ole)); *d = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE oo_DoVerb(IOleObject *This, LONG verb, LPMSG msg, IOleClientSite *site, LONG index, HWND parent, LPCRECT rect) {
    L("obj%d:DoVerb(%ld,%s)", ID(This, ole), verb, who(site));
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE oo_EnumVerbs(IOleObject *This, IEnumOLEVERB **e) { L("obj%d:EnumVerbs", ID(This, ole)); *e = NULL; return OLE_S_USEREG; }
static HRESULT STDMETHODCALLTYPE oo_Update(IOleObject *This) { L("obj%d:Update", ID(This, ole)); return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_IsUpToDate(IOleObject *This) { L("obj%d:IsUpToDate", ID(This, ole)); return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_GetUserClassID(IOleObject *This, CLSID *c) { L("obj%d:GetUserClassID", ID(This, ole)); *c = CLSID_P1; return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_GetUserType(IOleObject *This, DWORD form, LPOLESTR *t) { L("obj%d:GetUserType(%lu)", ID(This, ole), form); *t = NULL; return OLE_S_USEREG; }
static HRESULT STDMETHODCALLTYPE oo_SetExtent(IOleObject *This, DWORD aspect, SIZEL *s) { L("obj%d:SetExtent(%lu)", ID(This, ole), aspect); return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_GetExtent(IOleObject *This, DWORD aspect, SIZEL *s) { L("obj%d:GetExtent(%lu)", ID(This, ole), aspect); s->cx = 100; s->cy = 100; return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_Advise(IOleObject *This, IAdviseSink *sink, DWORD *cookie) { L("obj%d:Advise(%s)", ID(This, ole), who(sink)); *cookie = 1624; return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_Unadvise(IOleObject *This, DWORD cookie) { L("obj%d:Unadvise(%lu)", ID(This, ole), cookie); return S_OK; }
static HRESULT STDMETHODCALLTYPE oo_EnumAdvise(IOleObject *This, IEnumSTATDATA **e) { L("obj%d:EnumAdvise", ID(This, ole)); *e = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE oo_GetMiscStatus(IOleObject *This, DWORD aspect, DWORD *status) {
    L("obj%d:GetMiscStatus(%lu)", ID(This, ole), aspect);
    *status = g_misc;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE oo_SetColorScheme(IOleObject *This, LOGPALETTE *p) { L("obj%d:SetColorScheme", ID(This, ole)); return S_OK; }

static IOleObjectVtbl oo_vtbl = {
    oo_QI, oo_AddRef, oo_Release, oo_SetClientSite, oo_GetClientSite, oo_SetHostNames, oo_Close, oo_SetMoniker,
    oo_GetMoniker, oo_InitFromData, oo_GetClipboardData, oo_DoVerb, oo_EnumVerbs, oo_Update, oo_IsUpToDate,
    oo_GetUserClassID, oo_GetUserType, oo_SetExtent, oo_GetExtent, oo_Advise, oo_Unadvise, oo_EnumAdvise,
    oo_GetMiscStatus, oo_SetColorScheme,
};

/* IPersistStorage */
static HRESULT STDMETHODCALLTYPE ops_GetClassID(IPersistStorage *This, CLSID *c) { L("obj%d:PS.GetClassID", ID(This, ps)); *c = CLSID_P1; return S_OK; }
static HRESULT STDMETHODCALLTYPE ops_IsDirty(IPersistStorage *This) { L("obj%d:PS.IsDirty", ID(This, ps)); return S_FALSE; }
static HRESULT STDMETHODCALLTYPE ops_InitNew(IPersistStorage *This, IStorage *stg) { L("obj%d:PS.InitNew(%s)", ID(This, ps), stg ? "stg" : "null"); return S_OK; }
static HRESULT STDMETHODCALLTYPE ops_Load(IPersistStorage *This, IStorage *stg) { L("obj%d:PS.Load(%s)", ID(This, ps), stg ? "stg" : "null"); return S_OK; }
static HRESULT STDMETHODCALLTYPE ops_Save(IPersistStorage *This, IStorage *stg, BOOL same) {
    IStream *s = NULL;
    L("obj%d:PS.Save(%s,%d)", ID(This, ps), stg ? "stg" : "null", same);
    if (stg && SUCCEEDED(IStorage_CreateStream(stg, L"Probe", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &s))) {
        IStream_Write(s, "P624", 4, NULL);
        IStream_Release(s);
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ops_SaveCompleted(IPersistStorage *This, IStorage *stg) { L("obj%d:PS.SaveCompleted(%s)", ID(This, ps), stg ? "stg" : "null"); return S_OK; }
static HRESULT STDMETHODCALLTYPE ops_HandsOffStorage(IPersistStorage *This) { L("obj%d:PS.HandsOffStorage", ID(This, ps)); return S_OK; }
static IPersistStorageVtbl ops_vtbl = {ops_QI, ops_AddRef, ops_Release, ops_GetClassID, ops_IsDirty, ops_InitNew, ops_Load, ops_Save, ops_SaveCompleted, ops_HandsOffStorage};

/* IPersistStream */
static HRESULT STDMETHODCALLTYPE opm_GetClassID(IPersistStream *This, CLSID *c) { L("obj%d:PSM.GetClassID", ID(This, pstm)); *c = CLSID_P1; return S_OK; }
static HRESULT STDMETHODCALLTYPE opm_IsDirty(IPersistStream *This) { L("obj%d:PSM.IsDirty", ID(This, pstm)); return S_FALSE; }
static HRESULT STDMETHODCALLTYPE opm_Load(IPersistStream *This, IStream *s) {
    char b[5] = {0};
    ULONG got = 0;
    IStream_Read(s, b, 4, &got);
    L("obj%d:PSM.Load(%lu:%s)", ID(This, pstm), got, b);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE opm_Save(IPersistStream *This, IStream *s, BOOL clear) {
    L("obj%d:PSM.Save(%d)", ID(This, pstm), clear);
    IStream_Write(s, "P624", 4, NULL);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE opm_GetSizeMax(IPersistStream *This, ULARGE_INTEGER *size) { L("obj%d:PSM.GetSizeMax", ID(This, pstm)); size->QuadPart = 4; return S_OK; }
static IPersistStreamVtbl opm_vtbl = {opm_QI, opm_AddRef, opm_Release, opm_GetClassID, opm_IsDirty, opm_Load, opm_Save, opm_GetSizeMax};

/* IDataObject (of the embedded object) */
static HRESULT STDMETHODCALLTYPE odo_GetData(IDataObject *This, FORMATETC *f, STGMEDIUM *m) { L("obj%d:GetData(%u)", ID(This, data), f->cfFormat); return DV_E_FORMATETC; }
static HRESULT STDMETHODCALLTYPE odo_GetDataHere(IDataObject *This, FORMATETC *f, STGMEDIUM *m) { L("obj%d:GetDataHere(%u)", ID(This, data), f->cfFormat); return DV_E_FORMATETC; }
static HRESULT STDMETHODCALLTYPE odo_QueryGetData(IDataObject *This, FORMATETC *f) { L("obj%d:QueryGetData(%u)", ID(This, data), f->cfFormat); return DV_E_FORMATETC; }
static HRESULT STDMETHODCALLTYPE odo_GetCanonicalFormatEtc(IDataObject *This, FORMATETC *a, FORMATETC *b) { L("obj%d:GetCanonicalFormatEtc", ID(This, data)); return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE odo_SetData(IDataObject *This, FORMATETC *f, STGMEDIUM *m, BOOL release) { L("obj%d:SetData(%u)", ID(This, data), f->cfFormat); return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE odo_EnumFormatEtc(IDataObject *This, DWORD dir, IEnumFORMATETC **e) { L("obj%d:EnumFormatEtc(%lu)", ID(This, data), dir); *e = NULL; return OLE_S_USEREG; }
static HRESULT STDMETHODCALLTYPE odo_DAdvise(IDataObject *This, FORMATETC *f, DWORD adv, IAdviseSink *sink, DWORD *cookie) {
    L("obj%d:DAdvise(%u,%lu,%s)", ID(This, data), f ? f->cfFormat : 0, adv, who(sink));
    *cookie = 1625;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE odo_DUnadvise(IDataObject *This, DWORD cookie) { L("obj%d:DUnadvise(%lu)", ID(This, data), cookie); return S_OK; }
static HRESULT STDMETHODCALLTYPE odo_EnumDAdvise(IDataObject *This, IEnumSTATDATA **e) { L("obj%d:EnumDAdvise", ID(This, data)); *e = NULL; return E_NOTIMPL; }
static IDataObjectVtbl odo_vtbl = {odo_QI, odo_AddRef, odo_Release, odo_GetData, odo_GetDataHere, odo_QueryGetData, odo_GetCanonicalFormatEtc, odo_SetData, odo_EnumFormatEtc, odo_DAdvise, odo_DUnadvise, odo_EnumDAdvise};

/* IRunnableObject */
static HRESULT STDMETHODCALLTYPE oro_GetRunningClass(IRunnableObject *This, CLSID *c) { L("obj%d:GetRunningClass", ID(This, run)); *c = CLSID_P1; return S_OK; }
static HRESULT STDMETHODCALLTYPE oro_Run(IRunnableObject *This, IBindCtx *b) { L("obj%d:Run(%s)", ID(This, run), b ? "bc" : "null"); return S_OK; }
static BOOL STDMETHODCALLTYPE oro_IsRunning(IRunnableObject *This) { L("obj%d:IsRunning", ID(This, run)); return TRUE; }
static HRESULT STDMETHODCALLTYPE oro_LockRunning(IRunnableObject *This, BOOL lock, BOOL last) { L("obj%d:LockRunning(%d,%d)", ID(This, run), lock, last); return S_OK; }
static HRESULT STDMETHODCALLTYPE oro_SetContainedObject(IRunnableObject *This, BOOL contained) { L("obj%d:SetContainedObject(%d)", ID(This, run), contained); return S_OK; }
static IRunnableObjectVtbl oro_vtbl = {oro_QI, oro_AddRef, oro_Release, oro_GetRunningClass, oro_Run, oro_IsRunning, oro_LockRunning, oro_SetContainedObject};

static Obj *new_obj(int full);

/* IOleItemContainer */
static HRESULT STDMETHODCALLTYPE oic_ParseDisplayName(IOleItemContainer *This, IBindCtx *b, LPOLESTR name, ULONG *eaten, IMoniker **mk) {
    L("obj%d:ParseDisplayName(%ls)", ID(This, cont), name);
    *eaten = 0;
    *mk = NULL;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE oic_EnumObjects(IOleItemContainer *This, DWORD flags, IEnumUnknown **e) { L("obj%d:EnumObjects", ID(This, cont)); *e = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE oic_LockContainer(IOleItemContainer *This, BOOL lock) { L("obj%d:LockContainer(%d)", ID(This, cont), lock); return S_OK; }
static HRESULT STDMETHODCALLTYPE oic_GetObject(IOleItemContainer *This, LPOLESTR item, DWORD speed, IBindCtx *b, REFIID riid, void **out) {
    Obj *o;
    HRESULT hr;
    L("obj%d:GetObject(%ls,%lu,%s,%s)", ID(This, cont), item, speed, b ? "bc" : "null", iidname(riid));
    if (lstrcmpiW(item, L"Missing") == 0) { *out = NULL; return MK_E_NOOBJECT; }
    o = new_obj(1);
    hr = obj_qi(o, riid, out);
    return hr;
}
static HRESULT STDMETHODCALLTYPE oic_GetObjectStorage(IOleItemContainer *This, LPOLESTR item, IBindCtx *b, REFIID riid, void **out) {
    L("obj%d:GetObjectStorage(%ls,%s)", ID(This, cont), item, iidname(riid));
    *out = NULL;
    return MK_E_NOSTORAGE;
}
static HRESULT STDMETHODCALLTYPE oic_IsRunning(IOleItemContainer *This, LPOLESTR item) { L("obj%d:ItemIsRunning(%ls)", ID(This, cont), item); return S_OK; }
static IOleItemContainerVtbl oic_vtbl = {oic_QI, oic_AddRef, oic_Release, oic_ParseDisplayName, oic_EnumObjects, oic_LockContainer, oic_GetObject, oic_GetObjectStorage, oic_IsRunning};

/* IOleCache (objects with full == 2) */
static HRESULT STDMETHODCALLTYPE occ_Cache(IOleCache *This, FORMATETC *f, DWORD advf, DWORD *conn) {
    L("obj%d:Cache(%u,%s,%lu,%ld,%lu,%lu)", ID(This, cache), f ? f->cfFormat : 0, f && f->ptd ? "ptd" : "null", f ? f->dwAspect : 0, f ? f->lindex : 0, f ? f->tymed : 0, advf);
    if (conn) *conn = 77;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE occ_Uncache(IOleCache *This, DWORD conn) { L("obj%d:Uncache(%lu)", ID(This, cache), conn); return S_OK; }
static HRESULT STDMETHODCALLTYPE occ_EnumCache(IOleCache *This, IEnumSTATDATA **e) { L("obj%d:EnumCache", ID(This, cache)); *e = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE occ_InitCache(IOleCache *This, IDataObject *d) { L("obj%d:InitCache(%s)", ID(This, cache), who(d)); return S_OK; }
static HRESULT STDMETHODCALLTYPE occ_SetData(IOleCache *This, FORMATETC *f, STGMEDIUM *m, BOOL rel) { L("obj%d:CacheSetData(%u)", ID(This, cache), f->cfFormat); return S_OK; }
static IOleCacheVtbl occ_vtbl = {occ_QI, occ_AddRef, occ_Release, occ_Cache, occ_Uncache, occ_EnumCache, occ_InitCache, occ_SetData};

static Obj *new_obj(int full) {
    Obj *o = (Obj *)calloc(1, sizeof(Obj));
    o->ole.lpVtbl = &oo_vtbl;
    o->ps.lpVtbl = &ops_vtbl;
    o->pstm.lpVtbl = &opm_vtbl;
    o->data.lpVtbl = &odo_vtbl;
    o->run.lpVtbl = &oro_vtbl;
    o->cont.lpVtbl = &oic_vtbl;
    o->cache.lpVtbl = &occ_vtbl;
    o->full = full;
    o->id = nobjs + 1;
    if (nobjs < 64) objs[nobjs++] = o;
    return o;
}

/* The client site. */
static HRESULT STDMETHODCALLTYPE site_QI(IOleClientSite *This, REFIID riid, void **out) {
    L("site:QI(%s)", iidname(riid));
    if (IsEqualIID(riid, &IID_IUnknown) || IsEqualIID(riid, &IID_IOleClientSite)) { *out = This; return S_OK; }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE site_AddRef(IOleClientSite *This) { return 2; }
static ULONG STDMETHODCALLTYPE site_Release(IOleClientSite *This) { return 1; }
static HRESULT STDMETHODCALLTYPE site_SaveObject(IOleClientSite *This) { L("site:SaveObject"); return S_OK; }
static HRESULT STDMETHODCALLTYPE site_GetMoniker(IOleClientSite *This, DWORD assign, DWORD which, IMoniker **mk) { L("site:GetMoniker(%lu,%lu)", assign, which); *mk = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE site_GetContainer(IOleClientSite *This, IOleContainer **c) { L("site:GetContainer"); *c = NULL; return E_NOINTERFACE; }
static HRESULT STDMETHODCALLTYPE site_ShowObject(IOleClientSite *This) { L("site:ShowObject"); return S_OK; }
static HRESULT STDMETHODCALLTYPE site_OnShowWindow(IOleClientSite *This, BOOL show) { L("site:OnShowWindow(%d)", show); return S_OK; }
static HRESULT STDMETHODCALLTYPE site_RequestNewObjectLayout(IOleClientSite *This) { L("site:RequestNewObjectLayout"); return S_OK; }
static IOleClientSiteVtbl site_vtbl = {site_QI, site_AddRef, site_Release, site_SaveObject, site_GetMoniker, site_GetContainer, site_ShowObject, site_OnShowWindow, site_RequestNewObjectLayout};
static IOleClientSite g_site_iface = {&site_vtbl};

/* The class objects: factory1 makes full objects, factory2 IUnknown-only
 * ones; both parse display names (IParseDisplayName at the same pointer
 * would need a second vtable: the factory answers it with E_NOINTERFACE
 * unless g_parse is set, then with its IParseDisplayName). */
typedef struct Parser { IParseDisplayName iface; } Parser;
static Parser g_parser;
static int g_parse;

static HRESULT STDMETHODCALLTYPE cf_QI(IClassFactory *This, REFIID riid, void **out) {
    L("%s:QI(%s)", who(This), iidname(riid));
    if (IsEqualIID(riid, &IID_IUnknown) || IsEqualIID(riid, &IID_IClassFactory)) { *out = This; return S_OK; }
    if (g_parse && IsEqualIID(riid, &IID_IParseDisplayName)) { *out = &g_parser.iface; return S_OK; }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE cf_AddRef(IClassFactory *This) { return 2; }
static ULONG STDMETHODCALLTYPE cf_Release(IClassFactory *This) { return 1; }
static HRESULT STDMETHODCALLTYPE cf_CreateInstance(IClassFactory *This, IUnknown *outer, REFIID riid, void **out) {
    Obj *o;
    L("%s:CreateInstance(%s,%s)", who(This), outer ? "outer" : "null", iidname(riid));
    o = new_obj(This == &g_factory1 ? 1 : This == &g_factory3 ? 2 : 0);
    return obj_qi(o, riid, out);
}
static HRESULT STDMETHODCALLTYPE cf_LockServer(IClassFactory *This, BOOL lock) { L("%s:LockServer(%d)", who(This), lock); return S_OK; }
static IClassFactoryVtbl cf_vtbl = {cf_QI, cf_AddRef, cf_Release, cf_CreateInstance, cf_LockServer};
static IClassFactory g_factory1 = {&cf_vtbl};
static IClassFactory g_factory2 = {&cf_vtbl};
static IClassFactory g_factory3 = {&cf_vtbl};

static HRESULT STDMETHODCALLTYPE pdn_QI(IParseDisplayName *This, REFIID riid, void **out) {
    L("parser:QI(%s)", iidname(riid));
    if (IsEqualIID(riid, &IID_IUnknown) || IsEqualIID(riid, &IID_IParseDisplayName)) { *out = This; return S_OK; }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE pdn_AddRef(IParseDisplayName *This) { return 2; }
static ULONG STDMETHODCALLTYPE pdn_Release(IParseDisplayName *This) { return 1; }
static HRESULT STDMETHODCALLTYPE pdn_Parse(IParseDisplayName *This, IBindCtx *b, LPOLESTR name, ULONG *eaten, IMoniker **mk) {
    L("parser:ParseDisplayName(%ls)", name);
    *eaten = lstrlenW(name);
    return CreateItemMoniker(L"!", L"Parsed", mk);
}
static IParseDisplayNameVtbl pdn_vtbl = {pdn_QI, pdn_AddRef, pdn_Release, pdn_Parse};
static Parser g_parser = {{&pdn_vtbl}};

/* A data object offering a list of formats. */
typedef struct Data { IDataObject iface; CLIPFORMAT formats[8]; int n; } Data;
typedef struct Fmts { IEnumFORMATETC iface; Data *d; int at; } Fmts;
static IEnumFORMATETCVtbl ef_vtbl;
static HRESULT STDMETHODCALLTYPE ef_QI(IEnumFORMATETC *This, REFIID riid, void **out) { *out = This; return S_OK; }
static ULONG STDMETHODCALLTYPE ef_AddRef(IEnumFORMATETC *This) { return 2; }
static ULONG STDMETHODCALLTYPE ef_Release(IEnumFORMATETC *This) { return 1; }
static TYMED tymed_of(CLIPFORMAT cf) {
    if (cf == CF_METAFILEPICT) return TYMED_MFPICT;
    if (cf == CF_ENHMETAFILE) return TYMED_ENHMF;
    if (cf == CF_BITMAP) return TYMED_GDI;
    if (cf == RegisterClipboardFormatW(L"Embed Source") || cf == RegisterClipboardFormatW(L"Embedded Object")) return TYMED_ISTORAGE;
    if (cf == RegisterClipboardFormatW(L"Link Source")) return TYMED_ISTREAM;
    return TYMED_HGLOBAL;
}
static HRESULT STDMETHODCALLTYPE ef_Next(IEnumFORMATETC *This, ULONG n, FORMATETC *out, ULONG *got) {
    Fmts *e = (Fmts *)This;
    ULONG i = 0;
    L("fmts:Next(%lu)", n);
    while (i < n && e->at < e->d->n) {
        out[i].cfFormat = e->d->formats[e->at++];
        out[i].ptd = NULL;
        out[i].dwAspect = DVASPECT_CONTENT;
        out[i].lindex = -1;
        out[i].tymed = tymed_of(out[i].cfFormat);
        i++;
    }
    if (got) *got = i;
    return i == n ? S_OK : S_FALSE;
}
static HRESULT STDMETHODCALLTYPE ef_Skip(IEnumFORMATETC *This, ULONG n) { ((Fmts *)This)->at += n; return S_OK; }
static HRESULT STDMETHODCALLTYPE ef_Reset(IEnumFORMATETC *This) { L("fmts:Reset"); ((Fmts *)This)->at = 0; return S_OK; }
static HRESULT STDMETHODCALLTYPE ef_Clone(IEnumFORMATETC *This, IEnumFORMATETC **out) { *out = NULL; return E_NOTIMPL; }
static IEnumFORMATETCVtbl ef_vtbl = {ef_QI, ef_AddRef, ef_Release, ef_Next, ef_Skip, ef_Reset, ef_Clone};

static const char *cfname(CLIPFORMAT cf) {
    static char text[4][64];
    static int next;
    next = (next + 1) % 4;
    if (cf >= 0xC000) {
        if (!GetClipboardFormatNameA(cf, text[next], 64)) sprintf(text[next], "%u", cf);
    } else sprintf(text[next], "%u", cf);
    return text[next];
}

static Obj *g_data_ps;
static int g_fill;
static HRESULT STDMETHODCALLTYPE da_QI(IDataObject *This, REFIID riid, void **out) {
    L("data:QI(%s)", iidname(riid));
    if (IsEqualIID(riid, &IID_IUnknown) || IsEqualIID(riid, &IID_IDataObject)) { *out = This; return S_OK; }
    if (g_data_ps && IsEqualIID(riid, &IID_IPersistStorage)) { *out = &g_data_ps->ps; return S_OK; }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE da_AddRef(IDataObject *This) { return 2; }
static ULONG STDMETHODCALLTYPE da_Release(IDataObject *This) { return 1; }
static int da_has(Data *d, CLIPFORMAT cf) { int i; for (i = 0; i < d->n; i++) if (d->formats[i] == cf) return 1; return 0; }
static HRESULT STDMETHODCALLTYPE da_GetData(IDataObject *This, FORMATETC *f, STGMEDIUM *m) {
    L("data:GetData(%s,%lu)", cfname(f->cfFormat), f->tymed);
    return DV_E_FORMATETC;
}
static HRESULT STDMETHODCALLTYPE da_GetDataHere(IDataObject *This, FORMATETC *f, STGMEDIUM *m) {
    L("data:GetDataHere(%s,%lu,%lu)", cfname(f->cfFormat), f->tymed, m->tymed);
    if (g_fill && m->tymed == TYMED_ISTORAGE && m->pstg && da_has((Data *)This, f->cfFormat)) {
        IStream *st = NULL;
        WriteClassStg(m->pstg, &CLSID_P1);
        if (SUCCEEDED(IStorage_CreateStream(m->pstg, L"Probe", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &st))) {
            IStream_Write(st, "P624", 4, NULL);
            IStream_Release(st);
        }
        return S_OK;
    }
    return DV_E_FORMATETC;
}
static HRESULT STDMETHODCALLTYPE da_QueryGetData(IDataObject *This, FORMATETC *f) {
    HRESULT hr = da_has((Data *)This, f->cfFormat) ? S_OK : DV_E_FORMATETC;
    L("data:QueryGetData(%s,%lu,%lu,%ld)=%lx", cfname(f->cfFormat), f->tymed, f->dwAspect, f->lindex, hr);
    return hr;
}
static HRESULT STDMETHODCALLTYPE da_GetCanonicalFormatEtc(IDataObject *This, FORMATETC *a, FORMATETC *b) { L("data:GetCanonicalFormatEtc"); return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE da_SetData(IDataObject *This, FORMATETC *f, STGMEDIUM *m, BOOL rel) { L("data:SetData"); return E_NOTIMPL; }
static Fmts g_fmts;
static HRESULT STDMETHODCALLTYPE da_EnumFormatEtc(IDataObject *This, DWORD dir, IEnumFORMATETC **e) {
    L("data:EnumFormatEtc(%lu)", dir);
    g_fmts.iface.lpVtbl = &ef_vtbl;
    g_fmts.d = (Data *)This;
    g_fmts.at = 0;
    *e = &g_fmts.iface;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE da_DAdvise(IDataObject *This, FORMATETC *f, DWORD adv, IAdviseSink *s, DWORD *c) { L("data:DAdvise"); return OLE_E_ADVISENOTSUPPORTED; }
static HRESULT STDMETHODCALLTYPE da_DUnadvise(IDataObject *This, DWORD c) { L("data:DUnadvise"); return OLE_E_ADVISENOTSUPPORTED; }
static HRESULT STDMETHODCALLTYPE da_EnumDAdvise(IDataObject *This, IEnumSTATDATA **e) { L("data:EnumDAdvise"); *e = NULL; return OLE_E_ADVISENOTSUPPORTED; }
static IDataObjectVtbl da_vtbl = {da_QI, da_AddRef, da_Release, da_GetData, da_GetDataHere, da_QueryGetData, da_GetCanonicalFormatEtc, da_SetData, da_EnumFormatEtc, da_DAdvise, da_DUnadvise, da_EnumDAdvise};

/* ------------------------------------------------------------ registry */

static void regset(const WCHAR *path, const WCHAR *value, const WCHAR *data) {
    HKEY key;
    WCHAR full[512];
    swprintf(full, 512, L"Software\\Classes\\%ls", path);
    if (RegCreateKeyExW(HKEY_CURRENT_USER, full, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL) == 0) {
        if (data) RegSetValueExW(key, value, 0, REG_SZ, (const BYTE *)data, (DWORD)(wcslen(data) + 1) * 2);
        RegCloseKey(key);
    }
}

static void regdel(const WCHAR *path) {
    WCHAR full[512];
    swprintf(full, 512, L"Software\\Classes\\%ls", path);
    RegDeleteTreeW(HKEY_CURRENT_USER, full);
    RegDeleteKeyW(HKEY_CURRENT_USER, full);
}

static void register_classes(void) {
    regset(L"CLSID\\" P1_TEXT, NULL, L"Probe 1624 Object");
    regset(L"CLSID\\" P1_TEXT L"\\AuxUserType\\2", NULL, L"Probe1624");
    regset(L"CLSID\\" P1_TEXT L"\\AuxUserType\\3", NULL, L"Probe 1624 App");
    regset(L"CLSID\\" P1_TEXT L"\\MiscStatus", NULL, L"17");
    regset(L"CLSID\\" P1_TEXT L"\\MiscStatus\\4", NULL, L"33");
    regset(L"CLSID\\" P1_TEXT L"\\MiscStatus\\8", NULL, L"0x10");
    regset(L"CLSID\\" P1_TEXT L"\\Verb\\1", NULL, L"&Open,0,2");
    regset(L"CLSID\\" P1_TEXT L"\\Verb\\0", NULL, L"&Edit,0,2");
    regset(L"CLSID\\" P1_TEXT L"\\Verb\\-1", NULL, L"Show,0,0");
    regset(L"CLSID\\" P1_TEXT L"\\Verb\\10", NULL, L"Ten,8,1");
    regset(L"CLSID\\" P1_TEXT L"\\Verb\\2", NULL, L"Bad");
    regset(L"CLSID\\" P1_TEXT L"\\Verb\\x", NULL, L"Named,0,2");
    regset(L"CLSID\\" P1_TEXT L"\\DataFormats\\GetSet\\0", NULL, L"3,1,32,1");
    regset(L"CLSID\\" P1_TEXT L"\\DataFormats\\GetSet\\1", NULL, L"Embed Source,1,8,3");
    regset(L"CLSID\\" P1_TEXT L"\\DataFormats\\GetSet\\2", NULL, L"2,1,16,2");
    regset(L"CLSID\\" P1_TEXT L"\\DataFormats\\GetSet\\3", NULL, L"Probe1624Format,4,1,3");
    regset(L"CLSID\\" P1_TEXT L"\\ProgID", NULL, L"Probe1624.Object");
    regset(L"Probe1624.Object\\CLSID", NULL, P1_TEXT);
    regset(L"Probe1624.Object", NULL, L"Probe 1624 Object");
    regset(L"CLSID\\" P2_TEXT, NULL, L"Probe 1624 Second");
    regset(L"CLSID\\" P3_TEXT, NULL, L"Probe 1624 Third");
}

static void unregister_classes(void) {
    regdel(L"CLSID\\" P1_TEXT);
    regdel(L"CLSID\\" P2_TEXT);
    regdel(L"CLSID\\" P3_TEXT);
    regdel(L"Probe1624.Object");
}

static const CLSID *reg_classes[] = {&CLSID_P1, &CLSID_P3, &CLSID_PX};
static const char *reg_names[] = {"p1", "p3", "px"};

static void reg_round(void) {
    int c;
    for (c = 0; c < 3; c++) {
        DWORD form, aspect;
        HRESULT hr;
        IEnumOLEVERB *ev = NULL;
        IEnumFORMATETC *ef = NULL;
        for (form = 0; form <= 4; form++) {
            LPOLESTR text = (LPOLESTR)(ULONG_PTR)0xAAAA;
            hr = OleRegGetUserType(reg_classes[c], form, &text);
            printf("usertype %s form=%lu hr=%08lx text=", reg_names[c], form, hr);
            if (text == (LPOLESTR)(ULONG_PTR)0xAAAA) printf("untouched\n");
            else if (!text) printf("null\n");
            else { printf("%ls\n", text); CoTaskMemFree(text); }
        }
        for (aspect = 1; aspect <= 8; aspect <<= 1) {
            DWORD status = 0xAAAA;
            hr = OleRegGetMiscStatus(reg_classes[c], aspect, &status);
            printf("misc %s aspect=%lu hr=%08lx status=%lx\n", reg_names[c], aspect, hr, status);
        }
        ev = (IEnumOLEVERB *)(ULONG_PTR)0xAAAA;
        hr = OleRegEnumVerbs(reg_classes[c], &ev);
        printf("verbs %s hr=%08lx enum=%s\n", reg_names[c], hr, ev == (IEnumOLEVERB *)(ULONG_PTR)0xAAAA ? "untouched" : ev ? "obj" : "null");
        if (SUCCEEDED(hr) && ev) {
            OLEVERB v[4];
            ULONG got;
            int i;
            IEnumOLEVERB *clone = NULL;
            for (i = 0; i < 10; i++) {
                got = 99;
                hr = IEnumOLEVERB_Next(ev, 1, v, &got);
                printf("verb %s next hr=%08lx got=%lu", reg_names[c], hr, got);
                if (got == 1) {
                    printf(" verb=%ld name=%ls flags=%lu attribs=%lu", v[0].lVerb, v[0].lpszVerbName ? v[0].lpszVerbName : L"(null)", v[0].fuFlags, v[0].grfAttribs);
                    CoTaskMemFree(v[0].lpszVerbName);
                }
                printf("\n");
                if (hr != S_OK) break;
            }
            hr = IEnumOLEVERB_Reset(ev);
            printf("verb %s reset hr=%08lx", reg_names[c], hr);
            hr = IEnumOLEVERB_Skip(ev, 2);
            printf(" skip2 hr=%08lx", hr);
            got = 99;
            hr = IEnumOLEVERB_Next(ev, 4, v, &got);
            printf(" next4 hr=%08lx got=%lu first=%ld", hr, got, got ? v[0].lVerb : 0);
            for (i = 0; i < (int)got; i++) CoTaskMemFree(v[i].lpszVerbName);
            hr = IEnumOLEVERB_Skip(ev, 10);
            printf(" skip10 hr=%08lx", hr);
            hr = IEnumOLEVERB_Clone(ev, &clone);
            printf(" clone hr=%08lx", hr);
            if (clone) {
                IEnumOLEVERB_Reset(clone);
                got = 0;
                hr = IEnumOLEVERB_Next(clone, 1, v, &got);
                printf(" clone-next hr=%08lx verb=%ld", hr, got ? v[0].lVerb : 0);
                if (got) CoTaskMemFree(v[0].lpszVerbName);
                IEnumOLEVERB_Release(clone);
            }
            printf(" release=%lu\n", IEnumOLEVERB_Release(ev));
        }
        for (form = 1; form <= 2; form++) {
            ef = (IEnumFORMATETC *)(ULONG_PTR)0xAAAA;
            hr = OleRegEnumFormatEtc(reg_classes[c], form, &ef);
            printf("formats %s dir=%lu hr=%08lx enum=%s\n", reg_names[c], form, hr, ef == (IEnumFORMATETC *)(ULONG_PTR)0xAAAA ? "untouched" : ef ? "obj" : "null");
            if (SUCCEEDED(hr) && ef) {
                FORMATETC f;
                ULONG got;
                int i;
                for (i = 0; i < 8; i++) {
                    got = 99;
                    hr = IEnumFORMATETC_Next(ef, 1, &f, &got);
                    printf("format %s dir=%lu next hr=%08lx got=%lu", reg_names[c], form, hr, got);
                    if (got == 1) printf(" cf=%s ptd=%s aspect=%lu lindex=%ld tymed=%lu", cfname(f.cfFormat), f.ptd ? "set" : "null", f.dwAspect, f.lindex, f.tymed);
                    printf("\n");
                    if (hr != S_OK) break;
                }
                IEnumFORMATETC_Release(ef);
            }
        }
    }
    {
        HRESULT hr = OleRegGetUserType(&CLSID_P1, 1, NULL);
        printf("usertype nullout hr=%08lx\n", hr);
        hr = OleRegGetMiscStatus(&CLSID_P1, 1, NULL);
        printf("misc nullout hr=%08lx\n", hr);
    }
}

/* ------------------------------------------------------------- storage */

static IStorage *new_storage(void) {
    ILockBytes *lb = NULL;
    IStorage *stg = NULL;
    CreateILockBytesOnHGlobal(NULL, TRUE, &lb);
    StgCreateDocfileOnILockBytes(lb, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stg);
    ILockBytes_Release(lb);
    return stg;
}

static void dumpstg(const char *label, IStorage *stg) {
    IEnumSTATSTG *e = NULL;
    STATSTG st;
    printf("stg %s", label);
    if (SUCCEEDED(IStorage_Stat(stg, &st, STATFLAG_NONAME))) {
        printf(" class=");
        pguid(&st.clsid);
    }
    if (SUCCEEDED(IStorage_EnumElements(stg, 0, NULL, 0, &e))) {
        while (IEnumSTATSTG_Next(e, 1, &st, NULL) == S_OK) {
            const WCHAR *n = st.pwcsName;
            printf(" [");
            for (; *n; n++) {
                if (*n < 0x20) printf("\\x%02x", *n);
                else printf("%lc", *n);
            }
            printf(" type=%lu size=%lu", st.type, (ULONG)st.cbSize.QuadPart);
            if (st.type == STGTY_STREAM) {
                IStream *s = NULL;
                if (SUCCEEDED(IStorage_OpenStream(stg, st.pwcsName, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, 0, &s))) {
                    unsigned char b[256];
                    ULONG got = 0;
                    IStream_Read(s, b, sizeof b, &got);
                    printf(" data=");
                    hex(b, got);
                    IStream_Release(s);
                }
            }
            printf("]");
            CoTaskMemFree(st.pwcsName);
        }
        IEnumSTATSTG_Release(e);
    }
    printf("\n");
}

static void dumpstm(const char *label, IStream *s) {
    LARGE_INTEGER zero = {0};
    ULARGE_INTEGER end;
    unsigned char b[512];
    ULONG got = 0;
    IStream_Seek(s, zero, STREAM_SEEK_CUR, &end);
    IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
    IStream_Read(s, b, sizeof b, &got);
    printf("stm %s pos=%lu bytes=", label, (ULONG)end.QuadPart);
    hex(b, got);
    printf("\n");
    IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
}

static IStream *new_stream(void) {
    IStream *s = NULL;
    CreateStreamOnHGlobal(NULL, TRUE, &s);
    return s;
}

static void stg_round(void) {
    IStorage *stg = new_storage();
    IStream *s = new_stream();
    CLSID c;
    HRESULT hr;
    CLIPFORMAT cf;
    LPOLESTR user;
    memset(&c, 0xAA, sizeof c);
    hr = ReadClassStg(stg, &c);
    printf("readclassstg fresh hr=%08lx clsid=", hr); pguid(&c); printf("\n");
    hr = WriteClassStg(stg, &CLSID_P1);
    printf("writeclassstg hr=%08lx\n", hr);
    hr = ReadClassStg(stg, &c);
    printf("readclassstg hr=%08lx clsid=", hr); pguid(&c); printf("\n");
    hr = ReadClassStg(stg, NULL);
    printf("readclassstg nullout hr=%08lx\n", hr);
    hr = ReadClassStg(NULL, &c);
    printf("readclassstg nullstg hr=%08lx\n", hr);
    cf = 0xAAAA; user = (LPOLESTR)(ULONG_PTR)0xAAAA;
    hr = ReadFmtUserTypeStg(stg, &cf, &user);
    printf("readfmt fresh hr=%08lx cf=%x user=%s\n", hr, cf, user == (LPOLESTR)(ULONG_PTR)0xAAAA ? "untouched" : user ? "set" : "null");
    hr = WriteFmtUserTypeStg(stg, CF_TEXT, L"Probe 1624 Type");
    printf("writefmt text hr=%08lx\n", hr);
    dumpstg("after-writefmt-text", stg);
    hr = ReadFmtUserTypeStg(stg, &cf, &user);
    printf("readfmt text hr=%08lx cf=%x user=%ls\n", hr, cf, SUCCEEDED(hr) && user ? user : L"(null)");
    if (SUCCEEDED(hr)) CoTaskMemFree(user);
    hr = WriteFmtUserTypeStg(stg, (CLIPFORMAT)RegisterClipboardFormatW(L"Probe1624Format"), L"Second");
    printf("writefmt registered hr=%08lx\n", hr);
    dumpstg("after-writefmt-registered", stg);
    hr = ReadFmtUserTypeStg(stg, &cf, &user);
    printf("readfmt registered hr=%08lx cf=%s user=%ls\n", hr, cfname(cf), SUCCEEDED(hr) && user ? user : L"(null)");
    if (SUCCEEDED(hr)) CoTaskMemFree(user);
    hr = WriteFmtUserTypeStg(stg, 0, NULL);
    printf("writefmt zero-null hr=%08lx\n", hr);
    dumpstg("after-writefmt-zero", stg);
    hr = ReadFmtUserTypeStg(stg, &cf, &user);
    printf("readfmt zero-null hr=%08lx cf=%x user=%s\n", hr, cf, SUCCEEDED(hr) ? (user ? "set" : "null") : "-");
    if (SUCCEEDED(hr) && user) CoTaskMemFree(user);
    IStorage_Release(stg);

    stg = new_storage();
    hr = GetConvertStg(stg);
    printf("getconvert fresh hr=%08lx\n", hr);
    hr = SetConvertStg(stg, TRUE);
    printf("setconvert true hr=%08lx\n", hr);
    dumpstg("after-setconvert-true", stg);
    hr = GetConvertStg(stg);
    printf("getconvert set hr=%08lx\n", hr);
    hr = SetConvertStg(stg, FALSE);
    printf("setconvert false hr=%08lx\n", hr);
    dumpstg("after-setconvert-false", stg);
    hr = GetConvertStg(stg);
    printf("getconvert cleared hr=%08lx\n", hr);
    hr = GetConvertStg(NULL);
    printf("getconvert null hr=%08lx\n", hr);
    IStorage_Release(stg);

    stg = new_storage();
    hr = SetConvertStg(stg, FALSE);
    printf("setconvert fresh-false hr=%08lx\n", hr);
    dumpstg("after-setconvert-fresh-false", stg);
    IStorage_Release(stg);

    hr = ReadClassStm(s, &c);
    printf("readclassstm empty hr=%08lx\n", hr);
    hr = WriteClassStm(s, &CLSID_P1);
    printf("writeclassstm hr=%08lx\n", hr);
    dumpstm("after-writeclassstm", s);
    hr = ReadClassStm(s, &c);
    printf("readclassstm hr=%08lx clsid=", hr); pguid(&c); printf("\n");
    hr = ReadClassStm(NULL, &c);
    printf("readclassstm null hr=%08lx\n", hr);
    hr = WriteClassStm(NULL, &c);
    printf("writeclassstm null hr=%08lx\n", hr);
    IStream_Release(s);

    /* OleDoAutoConvert */
    stg = new_storage();
    {
        CLSID out;
        memset(&out, 0xAA, sizeof out);
        hr = OleDoAutoConvert(stg, &out);
        printf("autoconvert fresh hr=%08lx new=", hr); pguid(&out); printf("\n");
        WriteClassStg(stg, &CLSID_P1);
        WriteFmtUserTypeStg(stg, CF_TEXT, L"Probe 1624 Type");
        memset(&out, 0xAA, sizeof out);
        hr = OleDoAutoConvert(stg, &out);
        printf("autoconvert none hr=%08lx new=", hr); pguid(&out); printf("\n");
        hr = OleSetAutoConvert(&CLSID_P1, &CLSID_P2);
        printf("setautoconvert hr=%08lx\n", hr);
        memset(&out, 0xAA, sizeof out);
        hr = OleGetAutoConvert(&CLSID_P1, &out);
        printf("getautoconvert hr=%08lx new=", hr); pguid(&out); printf("\n");
        memset(&out, 0xAA, sizeof out);
        hr = OleDoAutoConvert(stg, &out);
        printf("autoconvert set hr=%08lx new=", hr); pguid(&out); printf("\n");
        dumpstg("after-autoconvert", stg);
        hr = OleSetAutoConvert(&CLSID_P1, &CLSID_NULL);
        printf("setautoconvert null hr=%08lx\n", hr);
        hr = OleGetAutoConvert(&CLSID_P1, &out);
        printf("getautoconvert cleared hr=%08lx new=", hr); pguid(&out); printf("\n");
        hr = OleDoAutoConvert(NULL, &out);
        printf("autoconvert nullstg hr=%08lx\n", hr);
    }
    IStorage_Release(stg);
}

/* ----------------------------------------------------------------- obj */

static void obj_round(void) {
    HRESULT hr;
    void *out;
    IStorage *stg;
    FORMATETC fe;
    Obj *o;
    static const struct { const char *label; DWORD render; int fmt; const CLSID *clsid; const IID *iid; int site; int stg; DWORD misc; } cases[] = {
        {"none", OLERENDER_NONE, 0, &CLSID_P1, &IID_IOleObject, 1, 1, 0},
        {"none-sitefirst", OLERENDER_NONE, 0, &CLSID_P1, &IID_IOleObject, 1, 1, OLEMISC_SETCLIENTSITEFIRST},
        {"draw", OLERENDER_DRAW, 0, &CLSID_P1, &IID_IOleObject, 1, 1, 0},
        {"format-text", OLERENDER_FORMAT, 1, &CLSID_P1, &IID_IOleObject, 1, 1, 0},
        {"asis", OLERENDER_ASIS, 0, &CLSID_P1, &IID_IOleObject, 1, 1, 0},
        {"unknown", OLERENDER_NONE, 0, &CLSID_P1, &IID_IUnknown, 1, 1, 0},
        {"persiststorage", OLERENDER_NONE, 0, &CLSID_P1, &IID_IPersistStorage, 1, 1, 0},
        {"nosite", OLERENDER_NONE, 0, &CLSID_P1, &IID_IOleObject, 0, 1, 0},
        {"nostg", OLERENDER_NONE, 0, &CLSID_P1, &IID_IOleObject, 1, 0, 0},
        {"minimal", OLERENDER_NONE, 0, &CLSID_P2, &IID_IUnknown, 1, 1, 0},
        {"minimal-ole", OLERENDER_NONE, 0, &CLSID_P2, &IID_IOleObject, 1, 1, 0},
        {"unregistered", OLERENDER_NONE, 0, &CLSID_PX, &IID_IOleObject, 1, 1, 0},
        {"badrender", 7, 0, &CLSID_P1, &IID_IOleObject, 1, 1, 0},
    };
    int i;
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        g_misc = cases[i].misc;
        stg = new_storage();
        fe.cfFormat = CF_TEXT; fe.ptd = NULL; fe.dwAspect = DVASPECT_CONTENT; fe.lindex = -1; fe.tymed = TYMED_HGLOBAL;
        out = (void *)(ULONG_PTR)0xAAAA;
        __try {
            hr = OleCreate(cases[i].clsid, cases[i].iid, cases[i].render, cases[i].fmt ? &fe : NULL,
                           cases[i].site ? &g_site_iface : NULL, cases[i].stg ? stg : NULL, &out);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)0xC0000005;
        }
        printf("olecreate %s hr=%08lx out=%s", cases[i].label, hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
        flushlog();
        dumpstg(cases[i].label, stg);
        if (SUCCEEDED(hr) && out) {
            ULONG refs = IUnknown_Release((IUnknown *)out);
            printf("olecreate %s release=%lu", cases[i].label, refs);
            flushlog();
        }
        IStorage_Release(stg);
    }
    g_misc = 0;
    stg = new_storage();
    out = NULL;
    hr = OleCreateEx(&CLSID_P1, &IID_IOleObject, 0, OLERENDER_NONE, 0, NULL, NULL, NULL, NULL, &g_site_iface, stg, &out);
    printf("olecreateex none hr=%08lx out=%s", hr, who(out));
    flushlog();
    if (out) IUnknown_Release((IUnknown *)out);
    IStorage_Release(stg);
    __try {
        hr = OleCreate(&CLSID_P1, &IID_IOleObject, OLERENDER_NONE, NULL, NULL, NULL, NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        hr = (HRESULT)0xC0000005;
    }
    printf("olecreate nullout hr=%08lx", hr);
    flushlog();

    /* OleSave, OleLoad */
    o = new_obj(1);
    stg = new_storage();
    hr = OleSave(&o->ps, stg, TRUE);
    printf("olesave same hr=%08lx", hr);
    flushlog();
    dumpstg("after-olesave", stg);
    hr = OleSave(&o->ps, stg, FALSE);
    printf("olesave notsame hr=%08lx", hr);
    flushlog();
    out = (void *)(ULONG_PTR)0xAAAA;
    hr = OleLoad(stg, &IID_IOleObject, &g_site_iface, &out);
    printf("oleload hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
    out = (void *)(ULONG_PTR)0xAAAA;
    hr = OleLoad(stg, &IID_IUnknown, NULL, &out);
    printf("oleload nosite hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
    IStorage_Release(stg);
    stg = new_storage();
    WriteClassStg(stg, &CLSID_PX);
    out = (void *)(ULONG_PTR)0xAAAA;
    hr = OleLoad(stg, &IID_IOleObject, &g_site_iface, &out);
    printf("oleload unregistered hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    IStorage_Release(stg);
    stg = new_storage();
    out = (void *)(ULONG_PTR)0xAAAA;
    hr = OleLoad(stg, &IID_IOleObject, &g_site_iface, &out);
    printf("oleload classnull hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    IStorage_Release(stg);
    stg = new_storage();
    WriteClassStg(stg, &CLSID_P2);
    out = (void *)(ULONG_PTR)0xAAAA;
    hr = OleLoad(stg, &IID_IOleObject, &g_site_iface, &out);
    printf("oleload minimal hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    IStorage_Release(stg);

    /* OleSaveToStream, OleLoadFromStream */
    {
        IStream *s = new_stream();
        hr = OleSaveToStream(&o->pstm, s);
        printf("olesavetostream hr=%08lx", hr);
        flushlog();
        dumpstm("after-olesavetostream", s);
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleLoadFromStream(s, &IID_IOleObject, &out);
        printf("oleloadfromstream hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
        flushlog();
        if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
        IStream_Release(s);
        s = new_stream();
        hr = OleSaveToStream(NULL, s);
        printf("olesavetostream null hr=%08lx", hr);
        flushlog();
        dumpstm("after-olesavetostream-null", s);
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleLoadFromStream(s, &IID_IUnknown, &out);
        printf("oleloadfromstream classnull hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
        flushlog();
        IStream_Release(s);
        s = new_stream();
        WriteClassStm(s, &CLSID_P2);
        IStream_Seek(s, (LARGE_INTEGER){0}, STREAM_SEEK_SET, NULL);
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleLoadFromStream(s, &IID_IUnknown, &out);
        printf("oleloadfromstream minimal hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
        flushlog();
        IStream_Release(s);
        s = new_stream();
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleLoadFromStream(s, &IID_IUnknown, &out);
        printf("oleloadfromstream empty hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
        flushlog();
        IStream_Release(s);
    }

    /* OleSetContainedObject, OleNoteObjectVisible, OleLockRunning */
    {
        Obj *m = new_obj(0);
        hr = OleSetContainedObject((IUnknown *)&o->ole, TRUE);
        printf("contained full-true hr=%08lx", hr); flushlog();
        hr = OleSetContainedObject((IUnknown *)&o->ole, FALSE);
        printf("contained full-false hr=%08lx", hr); flushlog();
        hr = OleSetContainedObject((IUnknown *)&m->ole, TRUE);
        printf("contained minimal hr=%08lx", hr); flushlog();
        hr = OleNoteObjectVisible((IUnknown *)&o->ole, TRUE);
        printf("visible full-true hr=%08lx refs=%ld", hr, o->refs); flushlog();
        hr = OleNoteObjectVisible((IUnknown *)&o->ole, FALSE);
        printf("visible full-false hr=%08lx refs=%ld", hr, o->refs); flushlog();
        hr = OleNoteObjectVisible((IUnknown *)&m->ole, TRUE);
        printf("visible minimal hr=%08lx refs=%ld", hr, m->refs); flushlog();
        hr = OleNoteObjectVisible((IUnknown *)&m->ole, FALSE);
        printf("visible minimal-false hr=%08lx refs=%ld", hr, m->refs); flushlog();
        hr = OleLockRunning((IUnknown *)&o->ole, TRUE, FALSE);
        printf("lockrunning full-lock hr=%08lx", hr); flushlog();
        hr = OleLockRunning((IUnknown *)&o->ole, FALSE, TRUE);
        printf("lockrunning full-unlock hr=%08lx", hr); flushlog();
        hr = OleLockRunning((IUnknown *)&m->ole, TRUE, FALSE);
        printf("lockrunning minimal-lock hr=%08lx refs=%ld", hr, m->refs); flushlog();
        hr = OleLockRunning((IUnknown *)&m->ole, FALSE, TRUE);
        printf("lockrunning minimal-unlock hr=%08lx refs=%ld", hr, m->refs); flushlog();
        hr = OleIsRunning(&o->ole);
        printf("isrunning full hr=%08lx", hr); flushlog();
        hr = OleRun((IUnknown *)&o->ole);
        printf("run full hr=%08lx", hr); flushlog();
        hr = OleRun((IUnknown *)&m->ole);
        printf("run minimal hr=%08lx", hr); flushlog();
    }

    /* OleQueryCreateFromData, OleQueryLinkFromData */
    {
        static const WCHAR *names[] = {L"Embedded Object", L"Embed Source", L"Link Source", L"FileName", L"FileNameW", L"Object Descriptor", L"Link Source Descriptor", L"Native", L"OwnerLink", L"ObjectLink"};
        static const struct { const char *label; int formats[3]; } sets[] = {
            {"none", {0}}, {"text", {CF_TEXT}}, {"embedded-object", {-1}}, {"embed-source", {-2}}, {"link-source", {-3}},
            {"filename", {-4}}, {"filenamew", {-5}}, {"metafilepict", {CF_METAFILEPICT}}, {"dib", {CF_DIB}},
            {"bitmap", {CF_BITMAP}}, {"enhmetafile", {CF_ENHMETAFILE}}, {"descriptor", {-6}}, {"native-ownerlink", {-8, -9}},
            {"objectlink", {-10}}, {"text-dib", {CF_TEXT, CF_DIB}}, {"hdrop", {CF_HDROP}}, {"palette", {CF_PALETTE}},
        };
        int s, k;
        for (s = 0; s < (int)(sizeof sets / sizeof sets[0]); s++) {
            Data d;
            d.iface.lpVtbl = &da_vtbl;
            d.n = 0;
            for (k = 0; k < 3 && sets[s].formats[k]; k++) {
                int f = sets[s].formats[k];
                d.formats[d.n++] = (CLIPFORMAT)(f > 0 ? f : RegisterClipboardFormatW(names[-f - 1]));
            }
            hr = OleQueryCreateFromData(&d.iface);
            printf("querycreate %s hr=%08lx", sets[s].label, hr); flushlog();
            hr = OleQueryLinkFromData(&d.iface);
            printf("querylink %s hr=%08lx", sets[s].label, hr); flushlog();
            if (s < 4 || s == 7) {
                stg = new_storage();
                out = (void *)(ULONG_PTR)0xAAAA;
                hr = OleCreateFromData(&d.iface, &IID_IOleObject, OLERENDER_DRAW, NULL, &g_site_iface, stg, &out);
                printf("createfromdata %s hr=%08lx out=%s", sets[s].label, hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
                if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
                IStorage_Release(stg);
                stg = new_storage();
                out = (void *)(ULONG_PTR)0xAAAA;
                hr = OleCreateStaticFromData(&d.iface, &IID_IOleObject, OLERENDER_DRAW, NULL, &g_site_iface, stg, &out);
                printf("createstatic %s hr=%08lx out=%s", sets[s].label, hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
                if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
                IStorage_Release(stg);
                stg = new_storage();
                out = (void *)(ULONG_PTR)0xAAAA;
                hr = OleCreateLinkFromData(&d.iface, &IID_IOleObject, OLERENDER_DRAW, NULL, &g_site_iface, stg, &out);
                printf("createlinkfromdata %s hr=%08lx out=%s", sets[s].label, hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
                if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
                IStorage_Release(stg);
            }
        }
        hr = OleQueryCreateFromData(NULL);
        printf("querycreate null hr=%08lx\n", hr);
    }

    /* OleCreateFromFile, OleCreateLinkToFile, OleCreateLink */
    {
        static const WCHAR *files[] = {L"C:\\NoSuch1624\\nosuch.txt", L"probe1624.txt"};
        WCHAR full[MAX_PATH];
        FILE *f = fopen("probe1624.txt", "wb");
        IMoniker *mk = NULL;
        int k;
        if (f) { fputs("probe", f); fclose(f); }
        for (k = 0; k < 2; k++) {
            if (k == 1) GetFullPathNameW(files[1], MAX_PATH, full, NULL);
            else wcscpy(full, files[0]);
            stg = new_storage();
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = OleCreateFromFile(&CLSID_NULL, full, &IID_IOleObject, OLERENDER_NONE, NULL, &g_site_iface, stg, &out);
            printf("createfromfile %s hr=%08lx out=%s", k ? "existing" : "missing", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : out ? "obj" : "null"); flushlog();
            if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
            IStorage_Release(stg);
            stg = new_storage();
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = OleCreateLinkToFile(full, &IID_IOleObject, OLERENDER_NONE, NULL, &g_site_iface, stg, &out);
            printf("createlinktofile %s hr=%08lx out=%s", k ? "existing" : "missing", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : out ? "obj" : "null"); flushlog();
            if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
            IStorage_Release(stg);
        }
        CreateItemMoniker(L"!", L"Item1", &mk);
        stg = new_storage();
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleCreateLink(mk, &IID_IOleObject, OLERENDER_NONE, NULL, &g_site_iface, stg, &out);
        printf("createlink item hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : out ? "obj" : "null"); flushlog();
        if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
        IStorage_Release(stg);
        IMoniker_Release(mk);
        DeleteFileA("probe1624.txt");
    }
}

/* --------------------------------------------------------------- treat */

static void treat_round(void) {
    CLSID out;
    HRESULT hr;
    HKEY key;
    void *obj;
    hr = CoGetTreatAsClass(&CLSID_P1, &out);
    printf("gettreatas none hr=%08lx new=", hr); pguid(&out); printf("\n");
    hr = CoTreatAsClass(&CLSID_P1, &CLSID_P2);
    printf("treatas set hr=%08lx", hr);
    printf(" hkcu=%d", RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\Classes\\CLSID\\" P1_TEXT L"\\TreatAs", 0, KEY_READ, &key) == 0 ? (RegCloseKey(key), 1) : 0);
    printf(" hklm=%d\n", RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"Software\\Classes\\CLSID\\" P1_TEXT L"\\TreatAs", 0, KEY_READ, &key) == 0 ? (RegCloseKey(key), 1) : 0);
    hr = CoGetTreatAsClass(&CLSID_P1, &out);
    printf("gettreatas set hr=%08lx new=", hr); pguid(&out); printf("\n");
    obj = NULL;
    hr = CoCreateInstance(&CLSID_P1, NULL, CLSCTX_INPROC_SERVER, &IID_IUnknown, &obj);
    printf("treatas create hr=%08lx out=%s", hr, who(obj)); flushlog();
    hr = CoTreatAsClass(&CLSID_P1, &CLSID_P1);
    printf("treatas self hr=%08lx\n", hr);
    hr = CoGetTreatAsClass(&CLSID_P1, &out);
    printf("gettreatas self hr=%08lx new=", hr); pguid(&out); printf("\n");
    hr = CoTreatAsClass(&CLSID_P1, &CLSID_P2);
    hr = CoTreatAsClass(&CLSID_P1, &CLSID_NULL);
    printf("treatas null hr=%08lx\n", hr);
    hr = CoGetTreatAsClass(&CLSID_P1, &out);
    printf("gettreatas cleared hr=%08lx new=", hr); pguid(&out); printf("\n");
    hr = CoTreatAsClass(&CLSID_PX, &CLSID_P2);
    printf("treatas unregistered hr=%08lx\n", hr);
    hr = CoGetTreatAsClass(&CLSID_PX, &out);
    printf("gettreatas unregistered hr=%08lx new=", hr); pguid(&out); printf("\n");
    hr = CoTreatAsClass(&CLSID_P3, &CLSID_PX);
    printf("treatas to-unregistered hr=%08lx\n", hr);
    hr = CoGetTreatAsClass(&CLSID_P3, &out);
    printf("gettreatas to-unregistered hr=%08lx new=", hr); pguid(&out); printf("\n");
    CoTreatAsClass(&CLSID_P3, &CLSID_NULL);
    hr = CoGetTreatAsClass(&CLSID_P1, NULL);
    printf("gettreatas nullout hr=%08lx\n", hr);
}

/* ------------------------------------------------------------------ mk */

static IBindCtx *g_bc;

static void mkshort(IMoniker *mk) {
    DWORD sys = 99;
    LPOLESTR name = NULL;
    HRESULT hr;
    if (!mk) { printf("null"); return; }
    IMoniker_IsSystemMoniker(mk, &sys);
    hr = IMoniker_GetDisplayName(mk, g_bc, NULL, &name);
    printf("mksys=%lu", sys);
    if (SUCCEEDED(hr)) { printf(" dn=%ls", name ? name : L"(null)"); CoTaskMemFree(name); }
    else printf(" dn-hr=%08lx", hr);
}

static void mkinfo(const char *label, IMoniker *mk) {
    DWORD sys = 99, hash = 0;
    CLSID c;
    HRESULT hr;
    ULARGE_INTEGER size;
    IMoniker *red = NULL, *inv = NULL;
    IStream *s;
    IEnumMoniker *e = (IEnumMoniker *)(ULONG_PTR)0xAAAA;
    LPOLESTR name = NULL;
    printf("mkinfo %s ", label);
    mkshort(mk);
    hr = IMoniker_IsSystemMoniker(mk, &sys);
    printf(" sys-hr=%08lx", hr);
    memset(&c, 0, sizeof c);
    hr = IMoniker_GetClassID(mk, &c);
    printf(" classid-hr=%08lx classid=", hr); pguid(&c);
    hr = IMoniker_Hash(mk, &hash);
    printf(" hash-hr=%08lx hash=%08lx", hr, hash);
    hr = IMoniker_IsDirty(mk);
    printf(" dirty=%08lx", hr);
    size.QuadPart = 0xAAAA;
    hr = IMoniker_GetSizeMax(mk, &size);
    printf(" sizemax-hr=%08lx sizemax=%lu", hr, (ULONG)size.QuadPart);
    hr = IMoniker_GetDisplayName(mk, NULL, NULL, &name);
    printf(" dn-nobc-hr=%08lx", hr);
    if (SUCCEEDED(hr)) CoTaskMemFree(name);
    s = new_stream();
    hr = IMoniker_Save(mk, s, TRUE);
    printf(" save-hr=%08lx", hr);
    if (SUCCEEDED(hr)) {
        LARGE_INTEGER zero = {0};
        ULARGE_INTEGER end;
        unsigned char b[512];
        ULONG got = 0;
        IStream_Seek(s, zero, STREAM_SEEK_CUR, &end);
        IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
        IStream_Read(s, b, sizeof b, &got);
        printf(" save=");
        hex(b, got);
    }
    IStream_Release(s);
    hr = IMoniker_Reduce(mk, g_bc, MKRREDUCE_ALL, NULL, &red);
    printf(" reduce-hr=%08lx reduce=%s", hr, red == mk ? "self" : red ? "other" : "null");
    if (red) IMoniker_Release(red);
    hr = IMoniker_Inverse(mk, &inv);
    printf(" inverse-hr=%08lx inverse=", hr);
    mkshort(inv);
    if (inv) IMoniker_Release(inv);
    hr = IMoniker_Enum(mk, TRUE, &e);
    printf(" enum-hr=%08lx enum=%s", hr, e == (IEnumMoniker *)(ULONG_PTR)0xAAAA ? "untouched" : e ? "obj" : "null");
    if (SUCCEEDED(hr) && e) {
        IMoniker *part;
        while (IEnumMoniker_Next(e, 1, &part, NULL) == S_OK) {
            printf(" part=(");
            mkshort(part);
            printf(")");
            IMoniker_Release(part);
        }
        IEnumMoniker_Release(e);
    }
    hr = IMoniker_IsRunning(mk, g_bc, NULL, NULL);
    printf(" running-hr=%08lx", hr);
    {
        FILETIME ft;
        hr = IMoniker_GetTimeOfLastChange(mk, g_bc, NULL, &ft);
        printf(" time-hr=%08lx", hr);
    }
    printf("\n");
}

/* Save then Load into a new object of the moniker's class. */
static void mkreload(const char *label, IMoniker *mk) {
    IStream *s = new_stream();
    HRESULT hr = OleSaveToStream((IPersistStream *)mk, s);
    void *out = NULL;
    printf("mkreload %s save-hr=%08lx", label, hr);
    IStream_Seek(s, (LARGE_INTEGER){0}, STREAM_SEEK_SET, NULL);
    hr = OleLoadFromStream(s, &IID_IMoniker, &out);
    printf(" load-hr=%08lx out=", hr);
    mkshort((IMoniker *)out);
    if (out) {
        printf(" equal=%08lx", IMoniker_IsEqual(mk, (IMoniker *)out));
        IMoniker_Release((IMoniker *)out);
    }
    IStream_Release(s);
    printf("\n");
}

static void mkcompose(const char *a, IMoniker *left, const char *b, IMoniker *right) {
    IMoniker *out;
    HRESULT hr;
    int generic;
    for (generic = 0; generic <= 1; generic++) {
        out = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = IMoniker_ComposeWith(left, right, generic, &out);
        printf("mkcompose %s+%s only=%d hr=%08lx out=", a, b, generic, hr);
        if (out == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched");
        else mkshort(out);
        printf("\n");
        if (out && out != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(out);
    }
    out = (IMoniker *)(ULONG_PTR)0xAAAA;
    hr = CreateGenericComposite(left, right, &out);
    printf("mkgeneric %s+%s hr=%08lx out=", a, b, hr);
    if (out == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched");
    else mkshort(out);
    printf("\n");
    if (out && out != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(out);
}

static void mkbind(const char *label, IMoniker *mk, IMoniker *left, const IID *iid) {
    void *out = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr = IMoniker_BindToObject(mk, g_bc, left, iid, &out);
    printf("mkbind %s %s hr=%08lx out=%s", label, iidname(iid), hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
}

static void mk_parse(const char *label, const WCHAR *text) {
    ULONG eaten = 0xAAAA;
    IMoniker *mk = (IMoniker *)(ULONG_PTR)0xAAAA;
    HRESULT hr = MkParseDisplayName(g_bc, text, &eaten, &mk);
    printf("mkparse %s hr=%08lx eaten=%lu mk=", label, hr, eaten);
    if (mk == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched");
    else mkshort(mk);
    if (SUCCEEDED(hr) && mk && mk != (IMoniker *)(ULONG_PTR)0xAAAA) {
        IEnumMoniker *e = NULL;
        if (SUCCEEDED(IMoniker_Enum(mk, TRUE, &e)) && e) {
            IMoniker *part;
            while (IEnumMoniker_Next(e, 1, &part, NULL) == S_OK) {
                printf(" part=(");
                mkshort(part);
                printf(")");
                IMoniker_Release(part);
            }
            IEnumMoniker_Release(e);
        }
    }
    flushlog();
    if (hr == S_OK || (mk && mk != (IMoniker *)(ULONG_PTR)0xAAAA)) {
        if (mk && mk != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(mk);
    }
    eaten = 0xAAAA;
    mk = (IMoniker *)(ULONG_PTR)0xAAAA;
    hr = MkParseDisplayNameEx(g_bc, text, &eaten, &mk);
    printf("mkparseex %s hr=%08lx eaten=%lu mk=", label, hr, eaten);
    if (mk == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched");
    else mkshort(mk);
    flushlog();
    if (mk && mk != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(mk);
}

static void cogetobject(const char *label, const WCHAR *text, const IID *iid) {
    void *out = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr = CoGetObject(text, NULL, iid, &out);
    printf("cogetobject %s %s hr=%08lx out=%s", label, iidname(iid), hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
    flushlog();
    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
}

static void mk_round(void) {
    IMoniker *cls1, *cls1b, *cls2, *clsx, *item, *item2, *itemup, *itemq, *itemnd, *anti, *anti2, *ptr, *ptr2, *file, *filerel, *comp, *comp2, *ptrcont, *missing;
    HRESULT hr;
    Obj *container = new_obj(1);
    Obj *target = new_obj(1);
    CreateBindCtx(0, &g_bc);
    hr = CreateClassMoniker(&CLSID_P1, &cls1);
    printf("create class hr=%08lx\n", hr);
    CreateClassMoniker(&CLSID_P1, &cls1b);
    CreateClassMoniker(&CLSID_P2, &cls2);
    CreateClassMoniker(&CLSID_PX, &clsx);
    hr = CreateItemMoniker(L"!", L"Item1", &item);
    printf("create item hr=%08lx\n", hr);
    CreateItemMoniker(L"!", L"item1", &item2);
    CreateItemMoniker(L"!", L"ITEM1", &itemup);
    CreateItemMoniker(L"?", L"Item1", &itemq);
    CreateItemMoniker(L"", L"Item1", &itemnd);
    CreateItemMoniker(L"!", L"Missing", &missing);
    hr = CreateAntiMoniker(&anti);
    printf("create anti hr=%08lx\n", hr);
    CreateAntiMoniker(&anti2);
    hr = CreatePointerMoniker((IUnknown *)&target->ole, &ptr);
    printf("create pointer hr=%08lx refs=%ld", hr, target->refs);
    flushlog();
    CreatePointerMoniker((IUnknown *)&target->ole, &ptr2);
    CreatePointerMoniker((IUnknown *)&container->ole, &ptrcont);
    CreateFileMoniker(L"C:\\a1624\\b.txt", &file);
    CreateFileMoniker(L"c.txt", &filerel);
    hr = CreateGenericComposite(file, item, &comp);
    printf("create composite hr=%08lx\n", hr);
    CreateGenericComposite(file, item, &comp2);
    {
        IMoniker *m = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = CreatePointerMoniker(NULL, &m);
        printf("create pointer-null hr=%08lx out=%s\n", hr, m == (IMoniker *)(ULONG_PTR)0xAAAA ? "untouched" : m ? "obj" : "null");
        if (SUCCEEDED(hr) && m) IMoniker_Release(m);
        m = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = CreateItemMoniker(NULL, L"x", &m);
        printf("create item-nulldelim hr=%08lx out=", hr);
        if (m == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched"); else mkshort(m);
        printf("\n");
        if (SUCCEEDED(hr) && m) { mkinfo("item-nulldelim", m); IMoniker_Release(m); }
        m = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = CreateItemMoniker(L"!", NULL, &m);
        printf("create item-nullitem hr=%08lx out=", hr);
        if (m == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched"); else mkshort(m);
        printf("\n");
        if (SUCCEEDED(hr) && m) { mkinfo("item-nullitem", m); IMoniker_Release(m); }
        hr = CreateClassMoniker(&CLSID_P1, NULL);
        printf("create class-nullout hr=%08lx\n", hr);
        hr = CreateItemMoniker(L"!", L"x", NULL);
        printf("create item-nullout hr=%08lx\n", hr);
        hr = CreateAntiMoniker(NULL);
        printf("create anti-nullout hr=%08lx\n", hr);
        m = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = CreateGenericComposite(NULL, NULL, &m);
        printf("create composite-nullnull hr=%08lx out=%s\n", hr, m == (IMoniker *)(ULONG_PTR)0xAAAA ? "untouched" : m ? "obj" : "null");
        m = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = CreateGenericComposite(NULL, item, &m);
        printf("create composite-null-item hr=%08lx out=%s\n", hr, m == item ? "right" : m ? "other" : "null");
        if (m && m != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(m);
        m = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = CreateGenericComposite(item, NULL, &m);
        printf("create composite-item-null hr=%08lx out=%s\n", hr, m == item ? "left" : m ? "other" : "null");
        if (m && m != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(m);
    }

    mkinfo("class", cls1);
    mkinfo("item", item);
    mkinfo("item-question", itemq);
    mkinfo("item-nodelim", itemnd);
    mkinfo("anti", anti);
    mkinfo("pointer", ptr);
    mkinfo("file", file);
    mkinfo("composite", comp);
    {
        IMoniker *aa = NULL, *aaa = NULL, *fia = NULL, *ii = NULL, *iii = NULL;
        CreateGenericComposite(anti, anti2, &aa);
        if (aa) { mkinfo("anti-anti", aa); CreateGenericComposite(aa, anti, &aaa); }
        if (aaa) { mkinfo("anti-anti-anti", aaa); IMoniker_Release(aaa); }
        if (aa) IMoniker_Release(aa);
        CreateGenericComposite(item, itemq, &ii);
        if (ii) { mkinfo("item-item", ii); CreateGenericComposite(ii, item2, &iii); }
        if (iii) { mkinfo("item-item-item", iii); IMoniker_Release(iii); }
        if (ii) IMoniker_Release(ii);
        CreateGenericComposite(comp, anti, &fia);
        printf("mkgeneric composite+anti out=");
        mkshort(fia);
        printf("\n");
        if (fia) IMoniker_Release(fia);
    }
    /* Hashes of item monikers. */
    {
        static const WCHAR *texts[] = {L"", L"a", L"A", L"b", L"ab", L"AB", L"abc", L"Item1", L"item1", L"ITEM1", L"Item2", L"\x00e9", L"\x00c9", L"zzzzzzzzzzzzzzzzzzzz", L"0123456789abcdef"};
        static const WCHAR *delims[] = {L"!", L"", L"?"};
        int t, d;
        for (d = 0; d < 3; d++)
            for (t = 0; t < (int)(sizeof texts / sizeof texts[0]); t++) {
                IMoniker *m = NULL;
                DWORD h = 0;
                if (FAILED(CreateItemMoniker(delims[d], texts[t], &m)) || !m) { printf("mkhash item delim=%d text=%d failed\n", d, t); continue; }
                IMoniker_Hash(m, &h);
                printf("mkhash item delim=%d text=%d hash=%08lx\n", d, t, h);
                IMoniker_Release(m);
            }
        for (t = 0; t < (int)(sizeof texts / sizeof texts[0]); t++) {
            IMoniker *m = NULL;
            DWORD h = 0;
            WCHAR path[64];
            swprintf(path, 64, L"C:\\%ls", texts[t]);
            m = NULL;
            if (SUCCEEDED(CreateFileMoniker(path, &m)) && m) {
                IMoniker_Hash(m, &h);
                printf("mkhash file text=%d hash=%08lx\n", t, h);
                IMoniker_Release(m);
            }
            m = NULL;
            if (SUCCEEDED(CreateFileMoniker(texts[t], &m)) && m) {
                IMoniker_Hash(m, &h);
                printf("mkhash filerel text=%d hash=%08lx\n", t, h);
                IMoniker_Release(m);
            }
        }
        {
            static const CLSID *cls[] = {&CLSID_P1, &CLSID_P2, &CLSID_PX, &CLSID_NULL, &IID_IUnknown};
            for (t = 0; t < 5; t++) {
                IMoniker *m = NULL;
                DWORD h = 0;
                CreateClassMoniker(cls[t], &m);
                IMoniker_Hash(m, &h);
                printf("mkhash class n=%d hash=%08lx data1=%08lx\n", t, h, cls[t]->Data1);
                IMoniker_Release(m);
            }
        }
        {
            DWORD h = 0;
            IMoniker_Hash(ptr, &h);
            printf("mkhash pointer low=%d\n", h == (DWORD)(ULONG_PTR)&target->ole);
            IMoniker_Hash(ptrcont, &h);
            printf("mkhash pointer2 low=%d\n", h == (DWORD)(ULONG_PTR)&container->ole);
        }
    }
    /* Equality. */
    {
        static const char *names[] = {"class", "class-same", "class2", "item", "item-lower", "item-upper", "item-question", "item-nodelim", "anti", "anti2", "pointer", "pointer-same", "pointer-other", "file", "composite", "composite-same"};
        IMoniker *all[16];
        int x, y;
        all[0] = cls1; all[1] = cls1b; all[2] = cls2; all[3] = item; all[4] = item2; all[5] = itemup; all[6] = itemq; all[7] = itemnd;
        all[8] = anti; all[9] = anti2; all[10] = ptr; all[11] = ptr2; all[12] = ptrcont; all[13] = file; all[14] = comp; all[15] = comp2;
        for (x = 0; x < 16; x++) {
            printf("mkequal %s", names[x]);
            for (y = 0; y < 16; y++) printf(" %s=%lx", names[y], IMoniker_IsEqual(all[x], all[y]));
            printf("\n");
        }
        for (x = 0; x < 16; x++) {
            IMoniker *p = (IMoniker *)(ULONG_PTR)0xAAAA;
            printf("mkprefix %s", names[x]);
            for (y = 0; y < 16; y += 3) {
                p = (IMoniker *)(ULONG_PTR)0xAAAA;
                hr = IMoniker_CommonPrefixWith(all[x], all[y], &p);
                printf(" %s=%lx:", names[y], hr);
                if (p == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched");
                else if (!p) printf("null");
                else { printf("%s", p == all[x] ? "self" : p == all[y] ? "other" : "new"); IMoniker_Release(p); }
            }
            printf("\n");
            printf("mkrelative %s", names[x]);
            for (y = 0; y < 16; y += 3) {
                p = (IMoniker *)(ULONG_PTR)0xAAAA;
                hr = IMoniker_RelativePathTo(all[x], all[y], &p);
                printf(" %s=%lx:", names[y], hr);
                if (p == (IMoniker *)(ULONG_PTR)0xAAAA) printf("untouched");
                else if (!p) printf("null");
                else { printf("%s", p == all[x] ? "self" : p == all[y] ? "other" : "new"); IMoniker_Release(p); }
            }
            printf("\n");
        }
    }
    /* Composition. */
    mkcompose("file", file, "filerel", filerel);
    mkcompose("file", file, "item", item);
    mkcompose("file", file, "anti", anti);
    mkcompose("file", file, "class", cls1);
    mkcompose("filerel", filerel, "filerel", filerel);
    mkcompose("item", item, "item", itemq);
    mkcompose("item", item, "anti", anti);
    mkcompose("item", item, "file", filerel);
    mkcompose("item", item, "class", cls1);
    mkcompose("anti", anti, "item", item);
    mkcompose("anti", anti, "anti", anti2);
    mkcompose("class", cls1, "item", item);
    mkcompose("class", cls1, "anti", anti);
    mkcompose("class", cls1, "class", cls2);
    mkcompose("class", cls1, "file", filerel);
    mkcompose("pointer", ptr, "item", item);
    mkcompose("pointer", ptr, "anti", anti);
    mkcompose("composite", comp, "item", itemq);
    mkcompose("composite", comp, "anti", anti);
    mkcompose("item", item, "composite", comp);
    {
        IMoniker *out = (IMoniker *)(ULONG_PTR)0xAAAA;
        hr = IMoniker_ComposeWith(item, NULL, FALSE, &out);
        printf("mkcompose item+null hr=%08lx out=%s\n", hr, out == item ? "self" : out == (IMoniker *)(ULONG_PTR)0xAAAA ? "untouched" : out ? "other" : "null");
        if (SUCCEEDED(hr) && out && out != (IMoniker *)(ULONG_PTR)0xAAAA) IMoniker_Release(out);
    }
    /* Save and Load. */
    mkreload("class", cls1);
    mkreload("item", item);
    mkreload("item-nodelim", itemnd);
    mkreload("anti", anti);
    mkreload("pointer", ptr);
    mkreload("file", file);
    mkreload("composite", comp);
    /* Binding. */
    {
        g_len = 0;
        mkbind("class", cls1, NULL, &IID_IClassFactory);
        mkbind("class", cls1, NULL, &IID_IUnknown);
        mkbind("class", cls1, NULL, &IID_IOleObject);
        mkbind("class-unregistered", clsx, NULL, &IID_IClassFactory);
        mkbind("class-leftpointer", cls1, ptr, &IID_IClassFactory);
        mkbind("item-noleft", item, NULL, &IID_IUnknown);
        mkbind("item-leftcontainer", item, ptrcont, &IID_IUnknown);
        mkbind("item-leftcontainer", item, ptrcont, &IID_IOleObject);
        mkbind("item-missing", missing, ptrcont, &IID_IUnknown);
        mkbind("pointer", ptr, NULL, &IID_IOleObject);
        mkbind("pointer", ptr, NULL, &IID_IClassFactory);
        mkbind("anti", anti, NULL, &IID_IUnknown);
        mkbind("file-missing", file, NULL, &IID_IUnknown);
        {
            IMoniker *pc = NULL, *ci = NULL, *pci = NULL;
            CreateGenericComposite(ptrcont, item, &pc);
            mkbind("composite-pointer-item", pc, NULL, &IID_IUnknown);
            CreateGenericComposite(cls1, item, &ci);
            mkbind("composite-class-item", ci, NULL, &IID_IUnknown);
            CreateGenericComposite(pc, itemq, &pci);
            mkbind("composite-pointer-item-item", pci, NULL, &IID_IUnknown);
            {
                void *out = (void *)(ULONG_PTR)0xAAAA;
                hr = IMoniker_BindToStorage(item, g_bc, ptrcont, &IID_IStorage, &out);
                printf("mkbindstorage item-leftcontainer hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : out ? "obj" : "null");
                flushlog();
                out = (void *)(ULONG_PTR)0xAAAA;
                hr = IMoniker_BindToStorage(cls1, g_bc, NULL, &IID_IStorage, &out);
                printf("mkbindstorage class hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : out ? "obj" : "null");
                flushlog();
                out = (void *)(ULONG_PTR)0xAAAA;
                hr = IMoniker_BindToStorage(ptr, g_bc, NULL, &IID_IOleObject, &out);
                printf("mkbindstorage pointer hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
                flushlog();
                if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
                hr = IMoniker_IsRunning(item, g_bc, ptrcont, NULL);
                printf("mkrunning item-leftcontainer hr=%08lx", hr);
                flushlog();
                hr = IMoniker_IsRunning(pc, g_bc, NULL, NULL);
                printf("mkrunning composite-pointer-item hr=%08lx", hr);
                flushlog();
            }
            if (pci) IMoniker_Release(pci);
            if (ci) IMoniker_Release(ci);
            if (pc) IMoniker_Release(pc);
        }
        {
            void *out = (void *)(ULONG_PTR)0xAAAA;
            hr = BindMoniker(cls1, 0, &IID_IClassFactory, &out);
            printf("bindmoniker class hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
            flushlog();
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = BindMoniker(ptr, 0, &IID_IUnknown, &out);
            printf("bindmoniker pointer hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
            flushlog();
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = BindMoniker(clsx, 0, &IID_IUnknown, &out);
            printf("bindmoniker class-unregistered hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
            flushlog();
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = BindMoniker(cls1, 1, &IID_IUnknown, &out);
            printf("bindmoniker class-flags1 hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
            flushlog();
        }
        /* Parsing. */
        mk_parse("clsid", L"clsid:16241624-1624-1624-1624-162416241601:");
        mk_parse("clsid-nocolon", L"clsid:16241624-1624-1624-1624-162416241601");
        mk_parse("clsid-braces", L"clsid:{16241624-1624-1624-1624-162416241601}");
        mk_parse("clsid-braces-colon", L"clsid:{16241624-1624-1624-1624-162416241601}:");
        mk_parse("clsid-upper", L"CLSID:16241624-1624-1624-1624-162416241601:");
        mk_parse("clsid-item", L"clsid:16241624-1624-1624-1624-162416241601:!Item1");
        mk_parse("clsid-unregistered", L"clsid:16241624-1624-1624-1624-162416241699:");
        mk_parse("clsid-unregistered-item", L"clsid:16241624-1624-1624-1624-162416241699:!Item1");
        mk_parse("clsid-bad", L"clsid:1624:");
        mk_parse("progid-at", L"@Probe1624.Object");
        mk_parse("progid-colon", L"Probe1624.Object:");
        mk_parse("progid-colon-rest", L"Probe1624.Object:rest");
        mk_parse("new-progid", L"new:Probe1624.Object");
        mk_parse("new-clsid", L"new:16241624-1624-1624-1624-162416241601");
        mk_parse("new-braces", L"new:{16241624-1624-1624-1624-162416241601}");
        mk_parse("bang-item", L"!Item1");
        g_parse = 1;
        mk_parse("progid-at-parser", L"@Probe1624.Object");
        mk_parse("progid-colon-parser", L"Probe1624.Object:rest");
        mk_parse("clsid-item-parser", L"clsid:16241624-1624-1624-1624-162416241601:!Item1");
        g_parse = 0;
        cogetobject("clsid", L"clsid:16241624-1624-1624-1624-162416241601:", &IID_IClassFactory);
        cogetobject("clsid", L"clsid:16241624-1624-1624-1624-162416241601:", &IID_IUnknown);
        cogetobject("clsid-unregistered", L"clsid:16241624-1624-1624-1624-162416241699:", &IID_IUnknown);
        cogetobject("new-progid", L"new:Probe1624.Object", &IID_IUnknown);
        cogetobject("new-clsid", L"new:16241624-1624-1624-1624-162416241601", &IID_IOleObject);
        cogetobject("new-minimal", L"new:16241624-1624-1624-1624-162416241602", &IID_IOleObject);
        cogetobject("relative", L"nosuch1624.txt", &IID_IUnknown);
        {
            BIND_OPTS opts = {sizeof opts, 0, STGM_READWRITE, 0};
            void *out = (void *)(ULONG_PTR)0xAAAA;
            hr = CoGetObject(L"new:Probe1624.Object", &opts, &IID_IUnknown, &out);
            printf("cogetobject new-opts hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
            flushlog();
            if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
            opts.cbStruct = 4;
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = CoGetObject(L"new:Probe1624.Object", &opts, &IID_IUnknown, &out);
            printf("cogetobject new-badopts hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out));
            flushlog();
        }
    }
    printf("mk refs pointer-target=%ld\n", target->refs);
}

/* ------------------------------------------------------------- round 2 */

static void qi_line(const char *label, IUnknown *u) {
    static const IID *iids[] = {&IID_IUnknown, &IID_IMoniker, &IID_IPersistStream, &IID_IPersist, &IID_IROTData, &IID_IMarshal, &IID_IClassFactory, &IID_IParseDisplayName};
    static const char *names[] = {"IUnknown", "IMoniker", "IPersistStream", "IPersist", "IROTData", "IMarshal", "IClassFactory", "IParseDisplayName"};
    int i;
    printf("mkqi %s", label);
    for (i = 0; i < 8; i++) {
        void *p = NULL;
        HRESULT hr = IUnknown_QueryInterface(u, iids[i], &p);
        printf(" %s=%lx:%s", names[i], hr, !p ? "null" : p == (void *)u ? "self" : "other");
        if (p) IUnknown_Release((IUnknown *)p);
    }
    printf("\n");
}

static void sizemax_line(const char *label, IMoniker *mk) {
    ULARGE_INTEGER size;
    IStream *s = new_stream();
    size.QuadPart = 0;
    IMoniker_GetSizeMax(mk, &size);
    printf("mksize %s before=%lu", label, (ULONG)size.QuadPart);
    IMoniker_Save(mk, s, TRUE);
    {
        LARGE_INTEGER zero = {0};
        ULARGE_INTEGER end;
        IStream_Seek(s, zero, STREAM_SEEK_CUR, &end);
        printf(" saved=%lu", (ULONG)end.QuadPart);
    }
    size.QuadPart = 0;
    IMoniker_GetSizeMax(mk, &size);
    printf(" after=%lu\n", (ULONG)size.QuadPart);
    IStream_Release(s);
}

static void r2_round(void) {
    HRESULT hr;
    ULONG eaten;
    IMoniker *nw = NULL, *nw2 = NULL, *item = NULL, *file = NULL, *anti = NULL, *cls = NULL, *ptr = NULL, *comp = NULL;
    Obj *target = new_obj(1);
    void *out;
    IStorage *stg;
    /* The new moniker. */
    hr = MkParseDisplayName(g_bc, L"new:Probe1624.Object", &eaten, &nw);
    printf("r2 new parse hr=%08lx\n", hr);
    MkParseDisplayName(g_bc, L"new:16241624-1624-1624-1624-162416241601", &eaten, &nw2);
    CreateItemMoniker(L"!", L"Item1", &item);
    CreateFileMoniker(L"C:\\a1624\\b.txt", &file);
    CreateAntiMoniker(&anti);
    CreateClassMoniker(&CLSID_P1, &cls);
    CreatePointerMoniker((IUnknown *)&target->ole, &ptr);
    CreateGenericComposite(file, item, &comp);
    if (nw) {
        mkinfo("new", nw);
        mkreload("new", nw);
        printf("mkequal new new2=%lx item=%lx\n", IMoniker_IsEqual(nw, nw2), IMoniker_IsEqual(nw, item));
        mkcompose("new", nw, "item", item);
        mkcompose("new", nw, "anti", anti);
        mkcompose("item", item, "new", nw);
        mkbind("new", nw, NULL, &IID_IUnknown);
        mkbind("new", nw, NULL, &IID_IOleObject);
        mkbind("new-leftpointer", nw, ptr, &IID_IUnknown);
        qi_line("new", (IUnknown *)nw);
    }
    qi_line("item", (IUnknown *)item);
    qi_line("file", (IUnknown *)file);
    qi_line("anti", (IUnknown *)anti);
    qi_line("class", (IUnknown *)cls);
    qi_line("pointer", (IUnknown *)ptr);
    qi_line("composite", (IUnknown *)comp);
    /* Sizes. */
    {
        static const WCHAR *paths[] = {L"C:\\a1624\\b.txt", L"c.txt", L"C:\\", L"x", L"C:\\a\\b\\c\\d\\e\\f.txt", L"..\\x.txt", L"C:\\\x0101.txt"};
        static const WCHAR *dl[] = {L"!", L"!", L"!!!", L"!!", L"", L"!", L"!"};
        static const WCHAR *il[] = {L"a", L"0123456789", L"ab", L"", L"", L"\x0101x", L"Item1"};
        int i;
        for (i = 0; i < 7; i++) {
            IMoniker *m = NULL;
            char label[32];
            CreateFileMoniker(paths[i], &m);
            sprintf(label, "file%d", i);
            if (m) { sizemax_line(label, m); mkinfo(label, m); IMoniker_Release(m); }
            m = NULL;
            CreateItemMoniker(dl[i], il[i], &m);
            sprintf(label, "item%d", i);
            if (m) { sizemax_line(label, m); if (i == 5) mkinfo(label, m); IMoniker_Release(m); }
        }
        sizemax_line("composite", comp);
        sizemax_line("class", cls);
        sizemax_line("anti", anti);
        {
            IMoniker *ic = NULL, *fi = NULL;
            CreateGenericComposite(item, cls, &ic);
            if (ic) { sizemax_line("item-class", ic); IMoniker_Release(ic); }
            CreateGenericComposite(file, file, &fi);
            CreateGenericComposite(item, file, &fi);
            if (fi) { sizemax_line("item-file", fi); IMoniker_Release(fi); }
        }
    }
    /* Display names with a moniker to the left. */
    {
        LPOLESTR name = NULL;
        hr = IMoniker_GetDisplayName(item, g_bc, file, &name);
        printf("mkdn item-leftfile hr=%08lx dn=%ls\n", hr, SUCCEEDED(hr) && name ? name : L"-");
        if (SUCCEEDED(hr)) CoTaskMemFree(name);
        name = NULL;
        hr = IMoniker_GetDisplayName(cls, g_bc, file, &name);
        printf("mkdn class-leftfile hr=%08lx dn=%ls\n", hr, SUCCEEDED(hr) && name ? name : L"-");
        if (SUCCEEDED(hr)) CoTaskMemFree(name);
        name = NULL;
        hr = IMoniker_GetDisplayName(anti, g_bc, file, &name);
        printf("mkdn anti-leftfile hr=%08lx dn=%ls\n", hr, SUCCEEDED(hr) && name ? name : L"-");
        if (SUCCEEDED(hr)) CoTaskMemFree(name);
    }
    /* Verbs keyed by a name that is not a number. */
    regset(L"CLSID\\" P3_TEXT L"\\Verb\\x", NULL, L"Named,0,2");
    {
        int round;
        for (round = 0; round < 2; round++) {
            IEnumOLEVERB *ev = NULL;
            OLEVERB v;
            ULONG got;
            hr = OleRegEnumVerbs(&CLSID_P3, &ev);
            printf("r2 verbs round=%d hr=%08lx", round, hr);
            while (ev && IEnumOLEVERB_Next(ev, 1, &v, &got) == S_OK) {
                printf(" [%ld %ls %lu %lu]", v.lVerb, v.lpszVerbName, v.fuFlags, v.grfAttribs);
                CoTaskMemFree(v.lpszVerbName);
            }
            printf("\n");
            if (ev) IEnumOLEVERB_Release(ev);
            regset(L"CLSID\\" P3_TEXT L"\\Verb\\5", NULL, L"Five,1");
            regset(L"CLSID\\" P3_TEXT L"\\Verb\\3", NULL, L"Three,,3");
        }
    }
    regdel(L"CLSID\\" P3_TEXT L"\\Verb");
    /* CompObj of storages of other classes. */
    {
        static const CLSID *classes[] = {&CLSID_NULL, &CLSID_P3, &CLSID_P2, &CLSID_PX};
        static const char *names[] = {"null", "p3", "p2", "px"};
        int i;
        for (i = 0; i < 4; i++) {
            char label[32];
            stg = new_storage();
            WriteClassStg(stg, classes[i]);
            hr = WriteFmtUserTypeStg(stg, 0, NULL);
            sprintf(label, "fmt-%s-zero", names[i]);
            printf("r2 writefmt %s hr=%08lx\n", label, hr);
            dumpstg(label, stg);
            hr = WriteFmtUserTypeStg(stg, CF_TEXT, L"T");
            sprintf(label, "fmt-%s-text", names[i]);
            printf("r2 writefmt %s hr=%08lx\n", label, hr);
            dumpstg(label, stg);
            IStorage_Release(stg);
        }
        stg = new_storage();
        WriteClassStg(stg, &CLSID_P1);
        WriteFmtUserTypeStg(stg, CF_TEXT, L"\x0101 wide");
        dumpstg("fmt-wide", stg);
        {
            CLIPFORMAT cf;
            LPOLESTR user = NULL;
            hr = ReadFmtUserTypeStg(stg, &cf, &user);
            printf("r2 readfmt wide hr=%08lx user=%ls\n", hr, SUCCEEDED(hr) && user ? user : L"-");
        }
        IStorage_Release(stg);
    }
    /* OleQueryCreateFromData of a data object with IPersistStorage. */
    {
        Data d;
        d.iface.lpVtbl = &da_vtbl;
        d.n = 0;
        g_data_ps = new_obj(1);
        hr = OleQueryCreateFromData(&d.iface);
        printf("r2 querycreate persist hr=%08lx", hr); flushlog();
        d.formats[d.n++] = CF_METAFILEPICT;
        hr = OleQueryCreateFromData(&d.iface);
        printf("r2 querycreate persist-static hr=%08lx", hr); flushlog();
        stg = new_storage();
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleCreateFromData(&d.iface, &IID_IOleObject, OLERENDER_NONE, NULL, &g_site_iface, stg, &out);
        printf("r2 createfromdata persist hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
        dumpstg("r2-createfromdata-persist", stg);
        if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
        IStorage_Release(stg);
        g_data_ps = NULL;
        g_fill = 1;
        {
            static const WCHAR *fmts[] = {L"Embed Source", L"Embedded Object"};
            static const DWORD renders[] = {OLERENDER_NONE, OLERENDER_DRAW};
            int k, r;
            for (k = 0; k < 2; k++)
                for (r = 0; r < 2; r++) {
                    d.n = 0;
                    d.formats[d.n++] = (CLIPFORMAT)RegisterClipboardFormatW(fmts[k]);
                    stg = new_storage();
                    out = (void *)(ULONG_PTR)0xAAAA;
                    hr = OleCreateFromData(&d.iface, &IID_IOleObject, renders[r], NULL, &g_site_iface, stg, &out);
                    printf("r2 createfromdata fill-%d render=%lu hr=%08lx out=%s", k, renders[r], hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
                    dumpstg("r2-createfromdata-fill", stg);
                    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
                    IStorage_Release(stg);
                }
        }
        g_fill = 0;
    }
    /* OleCreate of an object with a cache. */
    {
        static const struct { const char *label; DWORD render; CLIPFORMAT cf; DWORD tymed; } cases[] = {
            {"draw", OLERENDER_DRAW, 0, 0}, {"format-text", OLERENDER_FORMAT, CF_TEXT, TYMED_HGLOBAL},
            {"format-mfpict", OLERENDER_FORMAT, CF_METAFILEPICT, TYMED_MFPICT}, {"none", OLERENDER_NONE, 0, 0},
        };
        int i;
        FORMATETC fe;
        for (i = 0; i < 4; i++) {
            stg = new_storage();
            fe.cfFormat = cases[i].cf; fe.ptd = NULL; fe.dwAspect = DVASPECT_CONTENT; fe.lindex = -1; fe.tymed = cases[i].tymed;
            out = (void *)(ULONG_PTR)0xAAAA;
            hr = OleCreate(&CLSID_P3, &IID_IOleObject, cases[i].render, cases[i].cf ? &fe : NULL, &g_site_iface, stg, &out);
            printf("r2 olecreate cache-%s hr=%08lx out=%s", cases[i].label, hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
            if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
            IStorage_Release(stg);
        }
        stg = new_storage();
        fe.cfFormat = CF_METAFILEPICT; fe.ptd = NULL; fe.dwAspect = DVASPECT_CONTENT; fe.lindex = -1; fe.tymed = TYMED_MFPICT;
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleCreate(&CLSID_P1, &IID_IOleObject, OLERENDER_FORMAT, &fe, &g_site_iface, stg, &out);
        printf("r2 olecreate nocache-format-mfpict hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
        if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
        IStorage_Release(stg);
    }
    /* OleIsRunning of an object without IRunnableObject; OleLoad of a
     * class with a cache. */
    {
        Obj *m = new_obj(0);
        hr = OleIsRunning(&m->ole);
        printf("r2 isrunning minimal hr=%08lx", hr); flushlog();
        stg = new_storage();
        WriteClassStg(stg, &CLSID_P3);
        out = (void *)(ULONG_PTR)0xAAAA;
        hr = OleLoad(stg, &IID_IOleObject, &g_site_iface, &out);
        printf("r2 oleload cache hr=%08lx out=%s", hr, out == (void *)(ULONG_PTR)0xAAAA ? "untouched" : who(out)); flushlog();
        if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
        IStorage_Release(stg);
    }
    /* CoTreatAsClass's effect on OleCreate and the class moniker. */
    {
        hr = CoTreatAsClass(&CLSID_P1, &CLSID_P3);
        out = NULL;
        hr = CoGetClassObject(&CLSID_P1, CLSCTX_INPROC_SERVER, NULL, &IID_IClassFactory, &out);
        printf("r2 treatas getclassobject hr=%08lx out=%s", hr, who(out)); flushlog();
        mkbind("r2-treatas-class", cls, NULL, &IID_IClassFactory);
        CoTreatAsClass(&CLSID_P1, &CLSID_NULL);
    }
    if (nw) IMoniker_Release(nw);
    if (nw2) IMoniker_Release(nw2);
}

int main(void) {
    HRESULT hr;
    setvbuf(stdout, NULL, _IONBF, 0);
    hr = OleInitialize(NULL);
    printf("ole1624 ptr=%u init=%08lx\n", (unsigned)sizeof(void *), hr);
    unregister_classes();
    register_classes();
    fflush(stdout);
    __try { reg_round(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("\ncrash reg %08lx\n", GetExceptionCode()); }
    fflush(stdout);
    __try { stg_round(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("\ncrash stg %08lx\n", GetExceptionCode()); }
    fflush(stdout);
    {
        DWORD cookie1 = 0, cookie2 = 0;
        CoRegisterClassObject(&CLSID_P1, (IUnknown *)&g_factory1, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie1);
        CoRegisterClassObject(&CLSID_P2, (IUnknown *)&g_factory2, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie2);
        g_len = 0;
        __try { mk_round(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("\ncrash mk %08lx\n", GetExceptionCode()); }
        g_len = 0;
        __try { obj_round(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("\ncrash obj %08lx\n", GetExceptionCode()); }
        g_len = 0;
        __try { treat_round(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("\ncrash treat %08lx\n", GetExceptionCode()); }
        {
            DWORD cookie3 = 0;
            CoRegisterClassObject(&CLSID_P3, (IUnknown *)&g_factory3, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie3);
            g_len = 0;
            __try { r2_round(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("\ncrash r2 %08lx\n", GetExceptionCode()); }
            CoRevokeClassObject(cookie3);
        }
        CoRevokeClassObject(cookie1);
        CoRevokeClassObject(cookie2);
    }
    unregister_classes();
    OleUninitialize();
    return 0;
}
