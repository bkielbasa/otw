/* What oleaut32 does on the paths a script host, an event sink, a type
 * library importing another and an old automation server take (#624):
 *
 *   disp      CreateDispTypeInfo's description through DispGetIDsOfNames
 *             and DispInvoke (positional and named arguments, errors), and
 *             its ITypeComp;
 *   bind      ITypeComp::Bind and BindType of a library and of a
 *             dispinterface (with LHashValOfNameSys' hash and with 0);
 *   event     ITypeInfo::Invoke, DispInvoke and CreateStdDispatch's
 *             Invoke of a pure dispinterface's member: what the object
 *             is asked and called with;
 *   import    GetRefTypeInfo of a type another library imports, while
 *             that library is registered, after it is unregistered, and
 *             after its file is gone;
 *   getparam  DispGetParam's positions, named arguments and conversions.
 *
 * The libraries are made here with ICreateTypeLib2 in %TEMP%.
 *
 *   cl /nologo /W3 oleaut624.c oleaut32.lib ole32.lib uuid.lib
 *   oleaut624.exe > oleaut624.txt
 */
#define COBJMACROS
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <oleauto.h>
#include <stdio.h>

#ifdef _WIN64
#define SYS SYS_WIN64
#else
#define SYS SYS_WIN32
#endif

static const GUID LIB_A = {0x6240a000, 0x6240, 0x6240, {0x62, 0x40, 0, 0, 0, 0, 0, 0xa0}};
static const GUID IID_DA = {0x6240a001, 0x6240, 0x6240, {0x62, 0x40, 0, 0, 0, 0, 0, 0xa1}};
static const GUID CLSID_CA = {0x6240a002, 0x6240, 0x6240, {0x62, 0x40, 0, 0, 0, 0, 0, 0xa2}};
static const GUID LIB_B = {0x6240b000, 0x6240, 0x6240, {0x62, 0x40, 0, 0, 0, 0, 0, 0xb0}};
static const GUID CLSID_CB = {0x6240b001, 0x6240, 0x6240, {0x62, 0x40, 0, 0, 0, 0, 0, 0xb1}};

static void check(const char *what, HRESULT hr) {
    if (FAILED(hr)) printf("setup %s: %08lx\n", what, (unsigned long)hr);
}

/* ---- An object CreateDispTypeInfo describes: Add (slot 3), Name (4). */
typedef struct Obj { void **vt; LONG a, b; int calls; } Obj;
static HRESULT STDMETHODCALLTYPE o_qi(Obj *t, REFIID r, void **p) { (void)r; *p = t; return S_OK; }
static ULONG STDMETHODCALLTYPE o_ref(Obj *t) { (void)t; return 1; }
static LONG STDMETHODCALLTYPE o_add(Obj *t, LONG a, LONG b) { t->a = a; t->b = b; t->calls++; return a * 10 + b; }
static BSTR STDMETHODCALLTYPE o_name(Obj *t) { t->calls++; return SysAllocString(L"thing"); }
static void *obj_vt[] = {(void *)o_qi, (void *)o_ref, (void *)o_ref, (void *)o_add, (void *)o_name};

static void print_variant(const VARIANT *v) {
    printf("vt=%d", V_VT(v));
    if (V_VT(v) == VT_I4) printf(" i4=%ld", V_I4(v));
    if (V_VT(v) == VT_I2) printf(" i2=%d", V_I2(v));
    if (V_VT(v) == VT_BSTR) printf(" bstr=%ls", V_BSTR(v) ? V_BSTR(v) : L"(null)");
}

static void disp_invoke(const char *label, ITypeInfo *info, Obj *o, DISPID id, WORD flags, VARIANT *args, UINT n, DISPID *named, UINT nnamed) {
    DISPPARAMS p = {args, named, n, nnamed};
    VARIANT result;
    EXCEPINFO ex;
    UINT argerr = 0xEEEE;
    HRESULT hr;
    VariantInit(&result);
    memset(&ex, 0, sizeof ex);
    o->calls = 0; o->a = o->b = -99;
    hr = DispInvoke(o, info, id, flags, &p, &result, &ex, &argerr);
    printf("disp invoke %s: hr=%08lx argerr=%x calls=%d a=%ld b=%ld result ", label, (unsigned long)hr, argerr, o->calls, o->a, o->b);
    print_variant(&result);
    printf(" scode=%08lx\n", (unsigned long)ex.scode);
    VariantClear(&result);
}

static void names(const char *label, ITypeInfo *info, const OLECHAR **list, UINT n) {
    DISPID ids[4] = {-77, -77, -77, -77};
    HRESULT hr = DispGetIDsOfNames(info, (OLECHAR **)list, n, ids);
    UINT k;
    printf("%s:", label);
    for (k = 0; k < n; k++) printf(" %ls", list[k]);
    printf(" -> hr=%08lx ids", (unsigned long)hr);
    for (k = 0; k < n; k++) printf(" %ld", ids[k]);
    printf("\n");
}

static void disp(void) {
    PARAMDATA add_params[2] = {{L"a", VT_I4}, {L"b", VT_I4}};
    METHODDATA methods[2] = {
        {L"Add", add_params, 1, 3, CC_STDCALL, 2, DISPATCH_METHOD, VT_I4},
        {L"Name", NULL, 2, 4, CC_STDCALL, 0, DISPATCH_PROPERTYGET, VT_BSTR},
    };
    INTERFACEDATA data = {methods, 2};
    ITypeInfo *info = NULL, *iface = NULL;
    ITypeComp *comp = NULL;
    HREFTYPE href = 0;
    Obj o = {obj_vt};
    VARIANT v[3];
    DISPID named[2];
    HRESULT hr = CreateDispTypeInfo(&data, LOCALE_SYSTEM_DEFAULT, &info);
    printf("disp CreateDispTypeInfo: hr=%08lx\n", (unsigned long)hr);
    if (FAILED(hr)) return;
    {
        const OLECHAR *l1[] = {L"Add", L"b", L"a"};
        const OLECHAR *l2[] = {L"ADD"};
        const OLECHAR *l3[] = {L"Name"};
        const OLECHAR *l4[] = {L"Nothing"};
        const OLECHAR *l5[] = {L"Add", L"c"};
        names("disp names", info, l1, 3);
        names("disp names", info, l2, 1);
        names("disp names", info, l3, 1);
        names("disp names", info, l4, 1);
        names("disp names", info, l5, 2);
    }
    /* Positional: rgvarg last to first. */
    V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 3;
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 2;
    disp_invoke("positional a=2 b=3", info, &o, 1, DISPATCH_METHOD, v, 2, NULL, 0);
    /* Named: b first then a. */
    V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 3; named[0] = 1;
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 2; named[1] = 0;
    disp_invoke("named b=3 a=2", info, &o, 1, DISPATCH_METHOD, v, 2, named, 2);
    /* One named (b), one positional (a). */
    V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 4; named[0] = 1;
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 5;
    disp_invoke("named b=4 positional a=5", info, &o, 1, DISPATCH_METHOD, v, 2, named, 1);
    /* A named DISPID no parameter has. */
    V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 3;
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 2; named[0] = 0; named[1] = 5;
    disp_invoke("named a and 5", info, &o, 1, DISPATCH_METHOD, v, 2, named, 2);
    V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 3; named[0] = 5;
    disp_invoke("named 5 only", info, &o, 1, DISPATCH_METHOD, v, 1, named, 1);
    {
        DISPID n3[3] = {0, 1, 5};
        V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 3;
        V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 2;
        V_VT(&v[2]) = VT_I4; V_I4(&v[2]) = 1;
        disp_invoke("named a b and 5", info, &o, 1, DISPATCH_METHOD, v, 3, n3, 3);
        n3[0] = 1; n3[1] = 1;
        disp_invoke("named b twice", info, &o, 1, DISPATCH_METHOD, v, 2, n3, 2);
    }
    /* A string for a long; one that is no number. */
    V_VT(&v[0]) = VT_BSTR; V_BSTR(&v[0]) = SysAllocString(L"7");
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 1;
    disp_invoke("bstr 7", info, &o, 1, DISPATCH_METHOD, v, 2, NULL, 0);
    SysFreeString(V_BSTR(&v[0]));
    V_VT(&v[0]) = VT_BSTR; V_BSTR(&v[0]) = SysAllocString(L"x");
    disp_invoke("bstr x", info, &o, 1, DISPATCH_METHOD, v, 2, NULL, 0);
    SysFreeString(V_BSTR(&v[0]));
    /* Counts, members, kinds. */
    V_VT(&v[0]) = VT_I4; V_I4(&v[0]) = 1;
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 2;
    V_VT(&v[2]) = VT_I4; V_I4(&v[2]) = 3;
    disp_invoke("three", info, &o, 1, DISPATCH_METHOD, v, 3, NULL, 0);
    disp_invoke("one", info, &o, 1, DISPATCH_METHOD, v, 1, NULL, 0);
    disp_invoke("none", info, &o, 1, DISPATCH_METHOD, v, 0, NULL, 0);
    disp_invoke("dispid 99", info, &o, 99, DISPATCH_METHOD, v, 0, NULL, 0);
    disp_invoke("Name get", info, &o, 2, DISPATCH_PROPERTYGET, v, 0, NULL, 0);
    disp_invoke("Name as method", info, &o, 2, DISPATCH_METHOD, v, 0, NULL, 0);
    disp_invoke("Name as method|get", info, &o, 2, DISPATCH_METHOD | DISPATCH_PROPERTYGET, v, 0, NULL, 0);
    disp_invoke("Add as get", info, &o, 1, DISPATCH_PROPERTYGET, v, 2, NULL, 0);
    /* Its ITypeComp: the coclass's and its interface's. */
    hr = ITypeInfo_GetTypeComp(info, &comp);
    printf("disp coclass GetTypeComp: hr=%08lx\n", (unsigned long)hr);
    if (comp) {
        ITypeInfo *bound = NULL;
        DESCKIND kind = 77;
        BINDPTR ptr;
        ptr.lpfuncdesc = NULL;
        hr = ITypeComp_Bind(comp, L"Add", LHashValOfNameSys(SYS, 0, L"Add"), 0, &bound, &kind, &ptr);
        printf("disp coclass Bind Add: hr=%08lx kind=%d\n", (unsigned long)hr, kind);
        if (kind == DESCKIND_FUNCDESC) ITypeInfo_ReleaseFuncDesc(bound, ptr.lpfuncdesc);
        if (bound) ITypeInfo_Release(bound);
        ITypeComp_Release(comp);
        comp = NULL;
    }
    hr = ITypeInfo_GetRefTypeOfImplType(info, 0, &href);
    printf("disp coclass GetRefTypeOfImplType: hr=%08lx href=%08lx\n", (unsigned long)hr, (unsigned long)href);
    hr = ITypeInfo_GetRefTypeInfo(info, href, &iface);
    printf("disp coclass GetRefTypeInfo: hr=%08lx\n", (unsigned long)hr);
    if (iface) {
        hr = ITypeInfo_GetTypeComp(iface, &comp);
        printf("disp interface GetTypeComp: hr=%08lx\n", (unsigned long)hr);
    }
    if (comp) {
        ITypeInfo *bound = NULL;
        DESCKIND kind = 77;
        BINDPTR ptr;
        ptr.lpfuncdesc = NULL;
        hr = ITypeComp_Bind(comp, L"add", LHashValOfNameSys(SYS, 0, L"add"), 0, &bound, &kind, &ptr);
        printf("disp interface Bind add: hr=%08lx kind=%d", (unsigned long)hr, kind);
        if (kind == DESCKIND_FUNCDESC) {
            printf(" memid=%ld funckind=%d invkind=%d oVft=%d cParams=%d", ptr.lpfuncdesc->memid, ptr.lpfuncdesc->funckind, ptr.lpfuncdesc->invkind, ptr.lpfuncdesc->oVft, ptr.lpfuncdesc->cParams);
            ITypeInfo_ReleaseFuncDesc(bound, ptr.lpfuncdesc);
        }
        printf("\n");
        if (bound) ITypeInfo_Release(bound);
        ITypeComp_Release(comp);
    } else {
        printf("disp interface: no comp\n");
    }
    if (iface) ITypeInfo_Release(iface);
    ITypeInfo_Release(info);
}

/* ---- The libraries. */
static WCHAR path_a[MAX_PATH], path_b[MAX_PATH];

static void add_func(ICreateTypeInfo *ct, UINT index, MEMBERID memid, INVOKEKIND invkind, VARTYPE ret, VARTYPE param, LPOLESTR *names, UINT nnames) {
    FUNCDESC fd;
    ELEMDESC ed;
    memset(&fd, 0, sizeof fd);
    memset(&ed, 0, sizeof ed);
    ed.tdesc.vt = param;
    ed.paramdesc.wParamFlags = PARAMFLAG_FIN;
    fd.memid = memid;
    fd.funckind = FUNC_DISPATCH;
    fd.invkind = invkind;
    fd.callconv = CC_STDCALL;
    fd.cParams = param ? 1 : 0;
    fd.lprgelemdescParam = param ? &ed : NULL;
    fd.elemdescFunc.tdesc.vt = ret;
    check("AddFuncDesc", ICreateTypeInfo_AddFuncDesc(ct, index, &fd));
    if (invkind != INVOKE_PROPERTYPUT) check("SetFuncAndParamNames", ICreateTypeInfo_SetFuncAndParamNames(ct, index, names, nnames));
}

static ITypeInfo *dispatch_info(void) {
    ITypeLib *stdole = NULL;
    ITypeInfo *info = NULL;
    check("stdole", LoadRegTypeLib(&IID_StdOle, 2, 0, 0, &stdole));
    if (stdole) {
        check("IDispatch", ITypeLib_GetTypeInfoOfGuid(stdole, &IID_IDispatch, &info));
        ITypeLib_Release(stdole);
    }
    return info;
}

static void make_a(void) {
    ICreateTypeLib2 *lib = NULL;
    ICreateTypeInfo *da = NULL, *mode = NULL, *ca = NULL;
    ITypeInfo *idispatch = dispatch_info(), *da_info = NULL;
    HREFTYPE href = 0;
    LPOLESTR changed[] = {L"Changed", L"what"}, name[] = {L"Name"}, ping[] = {L"Ping"};
    VARDESC vd;
    VARIANT value;
    check("CreateTypeLib2 A", CreateTypeLib2(SYS, path_a, &lib));
    if (!lib) return;
    ICreateTypeLib2_SetGuid(lib, &LIB_A);
    ICreateTypeLib2_SetName(lib, L"ALIB624");
    ICreateTypeLib2_SetVersion(lib, 1, 0);
    ICreateTypeLib2_SetLcid(lib, LOCALE_NEUTRAL);
    check("DA", ICreateTypeLib2_CreateTypeInfo(lib, L"DA", TKIND_DISPATCH, &da));
    ICreateTypeInfo_SetGuid(da, &IID_DA);
    check("DA base", ICreateTypeInfo_AddRefTypeInfo(da, idispatch, &href));
    check("DA impl", ICreateTypeInfo_AddImplType(da, 0, href));
    add_func(da, 0, 1, INVOKE_FUNC, VT_VOID, VT_I4, changed, 2);
    add_func(da, 1, 0, INVOKE_PROPERTYGET, VT_BSTR, 0, name, 1);
    add_func(da, 2, 0, INVOKE_PROPERTYPUT, VT_VOID, VT_BSTR, name, 1);
    add_func(da, 3, 2, INVOKE_FUNC, VT_VOID, 0, ping, 1);
    check("DA layout", ICreateTypeInfo_LayOut(da));
    check("EMode", ICreateTypeLib2_CreateTypeInfo(lib, L"EMode", TKIND_ENUM, &mode));
    memset(&vd, 0, sizeof vd);
    vd.varkind = VAR_CONST;
    vd.elemdescVar.tdesc.vt = VT_I4;
    vd.lpvarValue = &value;
    V_VT(&value) = VT_I4;
    vd.memid = 0x40000000; V_I4(&value) = 1;
    check("Slow", ICreateTypeInfo_AddVarDesc(mode, 0, &vd));
    ICreateTypeInfo_SetVarName(mode, 0, L"Slow");
    vd.memid = 0x40000001; V_I4(&value) = 2;
    check("Fast", ICreateTypeInfo_AddVarDesc(mode, 1, &vd));
    ICreateTypeInfo_SetVarName(mode, 1, L"Fast");
    check("EMode layout", ICreateTypeInfo_LayOut(mode));
    check("CA", ICreateTypeLib2_CreateTypeInfo(lib, L"CA", TKIND_COCLASS, &ca));
    ICreateTypeInfo_SetGuid(ca, &CLSID_CA);
    ICreateTypeInfo_QueryInterface(da, &IID_ITypeInfo, (void **)&da_info);
    check("CA ref", ICreateTypeInfo_AddRefTypeInfo(ca, da_info, &href));
    check("CA impl", ICreateTypeInfo_AddImplType(ca, 0, href));
    check("CA flags", ICreateTypeInfo_SetImplTypeFlags(ca, 0, IMPLTYPEFLAG_FDEFAULT | IMPLTYPEFLAG_FSOURCE));
    check("CA layout", ICreateTypeInfo_LayOut(ca));
    check("save A", ICreateTypeLib2_SaveAllChanges(lib));
    ITypeInfo_Release(da_info);
    ICreateTypeInfo_Release(ca);
    ICreateTypeInfo_Release(mode);
    ICreateTypeInfo_Release(da);
    ICreateTypeLib2_Release(lib);
    if (idispatch) ITypeInfo_Release(idispatch);
}

static void make_b(void) {
    ICreateTypeLib2 *lib = NULL;
    ICreateTypeInfo *cb = NULL;
    ITypeLib *a = NULL;
    ITypeInfo *da = NULL;
    HREFTYPE href = 0;
    check("load A for B", LoadTypeLibEx(path_a, REGKIND_NONE, &a));
    if (!a) return;
    ITypeLib_GetTypeInfoOfGuid(a, &IID_DA, &da);
    check("CreateTypeLib2 B", CreateTypeLib2(SYS, path_b, &lib));
    ICreateTypeLib2_SetGuid(lib, &LIB_B);
    ICreateTypeLib2_SetName(lib, L"BLIB624");
    ICreateTypeLib2_SetVersion(lib, 1, 0);
    ICreateTypeLib2_SetLcid(lib, LOCALE_NEUTRAL);
    check("CB", ICreateTypeLib2_CreateTypeInfo(lib, L"CB", TKIND_COCLASS, &cb));
    ICreateTypeInfo_SetGuid(cb, &CLSID_CB);
    check("CB ref", ICreateTypeInfo_AddRefTypeInfo(cb, da, &href));
    printf("import B's href of A's DA: %08lx\n", (unsigned long)href);
    check("CB impl", ICreateTypeInfo_AddImplType(cb, 0, href));
    check("CB flags", ICreateTypeInfo_SetImplTypeFlags(cb, 0, IMPLTYPEFLAG_FDEFAULT));
    check("CB layout", ICreateTypeInfo_LayOut(cb));
    check("save B", ICreateTypeLib2_SaveAllChanges(lib));
    ICreateTypeInfo_Release(cb);
    ICreateTypeLib2_Release(lib);
    ITypeInfo_Release(da);
    ITypeLib_Release(a);
}

/* ---- Script-host binding. */
static void bind1(const char *label, ITypeComp *comp, const OLECHAR *name, WORD flags, BOOL hash) {
    ITypeInfo *bound = (ITypeInfo *)(ULONG_PTR)0x77;
    DESCKIND kind = 77;
    BINDPTR ptr;
    ULONG h = hash ? LHashValOfNameSys(SYS, 0, name) : 0;
    HRESULT hr;
    ptr.lpfuncdesc = (FUNCDESC *)(ULONG_PTR)0x77;
    hr = ITypeComp_Bind(comp, (LPOLESTR)name, h, flags, &bound, &kind, &ptr);
    printf("bind %s %ls flags=%d hash=%s: hr=%08lx kind=%d info=%s", label, name, flags, hash ? "yes" : "0", (unsigned long)hr, kind,
           bound == (ITypeInfo *)(ULONG_PTR)0x77 ? "untouched" : bound ? "set" : "null");
    if (SUCCEEDED(hr) && kind == DESCKIND_FUNCDESC) {
        printf(" memid=%ld funckind=%d invkind=%d cParams=%d", ptr.lpfuncdesc->memid, ptr.lpfuncdesc->funckind, ptr.lpfuncdesc->invkind, ptr.lpfuncdesc->cParams);
        ITypeInfo_ReleaseFuncDesc(bound, ptr.lpfuncdesc);
    } else if (SUCCEEDED(hr) && kind == DESCKIND_VARDESC) {
        printf(" memid=%ld varkind=%d", ptr.lpvardesc->memid, ptr.lpvardesc->varkind);
        ITypeInfo_ReleaseVarDesc(bound, ptr.lpvardesc);
    } else if (SUCCEEDED(hr) && kind == DESCKIND_TYPECOMP) {
        ITypeComp_Release(ptr.lptcomp);
    } else {
        printf(" ptr=%s", ptr.lpfuncdesc == (FUNCDESC *)(ULONG_PTR)0x77 ? "untouched" : ptr.lpfuncdesc ? "set" : "null");
    }
    printf("\n");
    if (SUCCEEDED(hr) && bound && bound != (ITypeInfo *)(ULONG_PTR)0x77) ITypeInfo_Release(bound);
}

static void bind_type(ITypeComp *comp, const OLECHAR *name, BOOL hash) {
    ITypeInfo *info = (ITypeInfo *)(ULONG_PTR)0x77;
    ITypeComp *inner = (ITypeComp *)(ULONG_PTR)0x77;
    ULONG h = hash ? LHashValOfNameSys(SYS, 0, name) : 0;
    HRESULT hr = ITypeComp_BindType(comp, (LPOLESTR)name, h, &info, &inner);
    BSTR got = NULL;
    printf("bindtype %ls hash=%s: hr=%08lx info=%s comp=%s", name, hash ? "yes" : "0", (unsigned long)hr,
           info == (ITypeInfo *)(ULONG_PTR)0x77 ? "untouched" : info ? "set" : "null", inner == (ITypeComp *)(ULONG_PTR)0x77 ? "untouched" : inner ? "set" : "null");
    if (SUCCEEDED(hr) && info && info != (ITypeInfo *)(ULONG_PTR)0x77) {
        ITypeInfo_GetDocumentation(info, MEMBERID_NIL, &got, NULL, NULL, NULL);
        printf(" name=%ls", got);
        SysFreeString(got);
        ITypeInfo_Release(info);
    }
    printf("\n");
}

static void bindings(void) {
    ITypeLib *a = NULL;
    ITypeComp *comp = NULL, *dcomp = NULL;
    ITypeInfo *da = NULL;
    check("load A", LoadTypeLibEx(path_a, REGKIND_NONE, &a));
    if (!a) return;
    printf("hash Add=%08lx add=%08lx Changed=%08lx\n", LHashValOfNameSys(SYS, 0, L"Add"), LHashValOfNameSys(SYS, 0, L"add"), LHashValOfNameSys(SYS, 0, L"Changed"));
    check("lib comp", ITypeLib_GetTypeComp(a, &comp));
    if (comp) {
        BOOL h;
        for (h = 1; h >= 0; h--) {
            bind1("lib", comp, L"DA", 0, h);
            bind1("lib", comp, L"EMode", 0, h);
            bind1("lib", comp, L"fast", 0, h);
            bind1("lib", comp, L"Changed", 0, h);
            bind1("lib", comp, L"CA", 0, h);
            bind1("lib", comp, L"Nothing", 0, h);
            bind_type(comp, L"da", h);
            bind_type(comp, L"Nothing", h);
        }
        ITypeComp_Release(comp);
    }
    ITypeLib_GetTypeInfoOfGuid(a, &IID_DA, &da);
    if (da && SUCCEEDED(ITypeInfo_GetTypeComp(da, &dcomp))) {
        BOOL h;
        for (h = 1; h >= 0; h--) {
            bind1("DA", dcomp, L"name", 0, h);
            bind1("DA", dcomp, L"Name", INVOKE_PROPERTYGET, h);
            bind1("DA", dcomp, L"Name", INVOKE_PROPERTYPUT, h);
            bind1("DA", dcomp, L"Name", INVOKE_FUNC, h);
            bind1("DA", dcomp, L"Changed", 0, h);
            bind1("DA", dcomp, L"Changed", INVOKE_PROPERTYGET, h);
            bind1("DA", dcomp, L"Invoke", 0, h);
            bind1("DA", dcomp, L"Nothing", 0, h);
            bind_type(dcomp, L"DA", h);
        }
        ITypeComp_Release(dcomp);
    }
    if (da) ITypeInfo_Release(da);
    ITypeLib_Release(a);
}

/* ---- An event sink: what it is asked and called with. */
typedef struct Sink { void **vt; int qis; IID asked; int invokes; DISPID id; IID riid; LCID lcid; WORD flags; DISPPARAMS *params; UINT cargs; LONG arg0; VARTYPE vt0; VARIANT *result; EXCEPINFO *ex; UINT *argerr; BOOL refuse; } Sink;
static HRESULT STDMETHODCALLTYPE s_qi(Sink *t, REFIID r, void **p) {
    t->qis++;
    t->asked = *r;
    if (t->refuse) { *p = NULL; return E_NOINTERFACE; }
    *p = t;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE s_ref(Sink *t) { (void)t; return 1; }
static HRESULT STDMETHODCALLTYPE s_count(Sink *t, UINT *n) { (void)t; *n = 0; return S_OK; }
static HRESULT STDMETHODCALLTYPE s_getinfo(Sink *t, UINT i, LCID l, ITypeInfo **p) { (void)t; (void)i; (void)l; *p = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE s_ids(Sink *t, REFIID r, LPOLESTR *n, UINT c, LCID l, DISPID *d) { (void)t; (void)r; (void)n; (void)c; (void)l; (void)d; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE s_invoke(Sink *t, DISPID id, REFIID riid, LCID lcid, WORD flags, DISPPARAMS *p, VARIANT *res, EXCEPINFO *ex, UINT *argerr) {
    t->invokes++;
    t->id = id; t->riid = *riid; t->lcid = lcid; t->flags = flags; t->params = p; t->result = res; t->ex = ex; t->argerr = argerr;
    t->cargs = p ? p->cArgs : 99;
    if (p && p->cArgs) { t->vt0 = V_VT(&p->rgvarg[0]); t->arg0 = V_I4(&p->rgvarg[0]); }
    return 0x80020003; /* DISP_E_MEMBERNOTFOUND: to see it passed on */
}
static void *sink_vt[] = {(void *)s_qi, (void *)s_ref, (void *)s_ref, (void *)s_count, (void *)s_getinfo, (void *)s_ids, (void *)s_invoke};

static void print_sink(const char *label, HRESULT hr, Sink *s, DISPPARAMS *p, VARIANT *res, EXCEPINFO *ex, UINT *argerr) {
    printf("event %s: hr=%08lx qis=%d asked_idispatch=%d invokes=%d", label, (unsigned long)hr, s->qis, IsEqualIID(&s->asked, &IID_IDispatch), s->invokes);
    if (s->invokes)
        printf(" id=%ld riid_null=%d lcid=%lx flags=%d same_params=%d cargs=%u vt0=%d arg0=%ld same_result=%d same_ex=%d same_argerr=%d", s->id, IsEqualIID(&s->riid, &IID_NULL),
               (unsigned long)s->lcid, s->flags, s->params == p, s->cargs, s->vt0, s->arg0, s->result == res, s->ex == ex, s->argerr == argerr);
    printf("\n");
}

static void event(void) {
    ITypeLib *a = NULL;
    ITypeInfo *da = NULL, *ca = NULL, *src = NULL;
    TYPEATTR *attr = NULL;
    HREFTYPE href = 0;
    int flags = -1;
    VARIANT arg, res;
    EXCEPINFO ex;
    UINT argerr = 0xEEEE;
    DISPPARAMS p = {&arg, NULL, 1, 0};
    Sink s;
    IUnknown *std = NULL;
    IDispatch *disp = NULL;
    HRESULT hr;
    check("load A", LoadTypeLibEx(path_a, REGKIND_NONE, &a));
    if (!a) return;
    ITypeLib_GetTypeInfoOfGuid(a, &CLSID_CA, &ca);
    ITypeInfo_GetImplTypeFlags(ca, 0, &flags);
    ITypeInfo_GetRefTypeOfImplType(ca, 0, &href);
    hr = ITypeInfo_GetRefTypeInfo(ca, href, &src);
    printf("event CA impl 0: flags=%d getref=%08lx\n", flags, (unsigned long)hr);
    ITypeLib_GetTypeInfoOfGuid(a, &IID_DA, &da);
    ITypeInfo_GetTypeAttr(da, &attr);
    printf("event DA attr: typekind=%d cFuncs=%d cVars=%d cImplTypes=%d cbSizeVft=%d wTypeFlags=%x\n", attr->typekind, attr->cFuncs, attr->cVars, attr->cImplTypes, attr->cbSizeVft, attr->wTypeFlags);
    ITypeInfo_ReleaseTypeAttr(da, attr);
    {
        const OLECHAR *l[] = {L"Changed", L"what"};
        const OLECHAR *l2[] = {L"Invoke"};
        names("event names", da, l, 2);
        names("event names", da, l2, 1);
    }
    V_VT(&arg) = VT_I4; V_I4(&arg) = 7;
    VariantInit(&res);
    memset(&ex, 0, sizeof ex);
    memset(&s, 0, sizeof s); s.vt = sink_vt;
    hr = ITypeInfo_Invoke(da, &s, 1, DISPATCH_METHOD, &p, &res, &ex, &argerr);
    print_sink("typeinfo invoke", hr, &s, &p, &res, &ex, &argerr);
    memset(&s, 0, sizeof s); s.vt = sink_vt;
    hr = ITypeInfo_Invoke(da, &s, 1, DISPATCH_METHOD, &p, NULL, NULL, NULL);
    print_sink("typeinfo invoke nulls", hr, &s, &p, NULL, NULL, NULL);
    memset(&s, 0, sizeof s); s.vt = sink_vt;
    hr = ITypeInfo_Invoke(da, &s, 77, DISPATCH_METHOD, &p, &res, &ex, &argerr);
    print_sink("typeinfo invoke 77", hr, &s, &p, &res, &ex, &argerr);
    memset(&s, 0, sizeof s); s.vt = sink_vt; s.refuse = TRUE;
    hr = ITypeInfo_Invoke(da, &s, 1, DISPATCH_METHOD, &p, &res, &ex, &argerr);
    print_sink("typeinfo invoke refused", hr, &s, &p, &res, &ex, &argerr);
    memset(&s, 0, sizeof s); s.vt = sink_vt;
    hr = DispInvoke(&s, da, 1, DISPATCH_METHOD, &p, &res, &ex, &argerr);
    print_sink("dispinvoke", hr, &s, &p, &res, &ex, &argerr);
    memset(&s, 0, sizeof s); s.vt = sink_vt;
    hr = CreateStdDispatch(NULL, &s, da, &std);
    printf("event CreateStdDispatch: hr=%08lx\n", (unsigned long)hr);
    if (std) {
        IUnknown_QueryInterface(std, &IID_IDispatch, (void **)&disp);
        memset(&s, 0, sizeof s); s.vt = sink_vt;
        hr = IDispatch_Invoke(disp, 1, &IID_NULL, 0x409, DISPATCH_METHOD, &p, &res, &ex, &argerr);
        print_sink("stddispatch invoke", hr, &s, &p, &res, &ex, &argerr);
        {
            OLECHAR *l[] = {L"changed", L"WHAT"};
            DISPID ids[2] = {-77, -77};
            hr = IDispatch_GetIDsOfNames(disp, &IID_NULL, l, 2, 0x409, ids);
            printf("event stddispatch names: hr=%08lx ids %ld %ld\n", (unsigned long)hr, ids[0], ids[1]);
        }
        IDispatch_Release(disp);
        IUnknown_Release(std);
    }
    if (src) ITypeInfo_Release(src);
    ITypeInfo_Release(ca);
    ITypeInfo_Release(da);
    ITypeLib_Release(a);
}

/* ---- A type another library imports. */
static void import_once(const char *label) {
    ITypeLib *b = NULL, *found = NULL;
    ITypeInfo *cb = NULL, *da = (ITypeInfo *)(ULONG_PTR)0x77;
    HREFTYPE href = 0;
    UINT index = 99;
    BSTR name = NULL;
    HRESULT hr = LoadTypeLibEx(path_b, REGKIND_NONE, &b);
    if (FAILED(hr)) { printf("import %s: load B %08lx\n", label, (unsigned long)hr); return; }
    ITypeLib_GetTypeInfoOfGuid(b, &CLSID_CB, &cb);
    ITypeInfo_GetRefTypeOfImplType(cb, 0, &href);
    hr = ITypeInfo_GetRefTypeInfo(cb, href, &da);
    printf("import %s: href=%08lx hr=%08lx info=%s", label, (unsigned long)href, (unsigned long)hr, da == (ITypeInfo *)(ULONG_PTR)0x77 ? "untouched" : da ? "set" : "null");
    if (SUCCEEDED(hr) && da) {
        ITypeInfo_GetDocumentation(da, MEMBERID_NIL, &name, NULL, NULL, NULL);
        printf(" name=%ls", name);
        SysFreeString(name);
        if (SUCCEEDED(ITypeInfo_GetContainingTypeLib(da, &found, &index))) {
            ITypeLib_GetDocumentation(found, -1, &name, NULL, NULL, NULL);
            printf(" lib=%ls index=%u", name, index);
            SysFreeString(name);
            ITypeLib_Release(found);
        }
        ITypeInfo_Release(da);
    }
    printf("\n");
    ITypeInfo_Release(cb);
    ITypeLib_Release(b);
}

static void import(void) {
    ITypeLib *a = NULL;
    HRESULT hr;
    check("load A", LoadTypeLibEx(path_a, REGKIND_NONE, &a));
    if (!a) return;
    hr = RegisterTypeLibForUser(a, path_a, NULL);
    printf("import register A: %08lx\n", (unsigned long)hr);
    ITypeLib_Release(a);
    a = NULL;
    hr = LoadRegTypeLib(&LIB_A, 1, 0, 0, &a);
    printf("import LoadRegTypeLib A: %08lx\n", (unsigned long)hr);
    if (a) ITypeLib_Release(a);
    import_once("registered");
    hr = UnRegisterTypeLibForUser(&LIB_A, 1, 0, LOCALE_NEUTRAL, SYS);
    printf("import unregister A: %08lx\n", (unsigned long)hr);
    a = NULL;
    hr = LoadRegTypeLib(&LIB_A, 1, 0, 0, &a);
    printf("import LoadRegTypeLib A: %08lx\n", (unsigned long)hr);
    if (a) ITypeLib_Release(a);
    import_once("unregistered, file there");
    printf("import delete A: %d\n", DeleteFileW(path_a));
    import_once("unregistered, no file");
}

/* ---- DispGetParam. */
static void getparam1(const char *label, DISPPARAMS *p, UINT position, VARTYPE vt) {
    VARIANT v;
    UINT argerr = 0xEEEE;
    HRESULT hr;
    VariantInit(&v);
    hr = DispGetParam(p, position, vt, &v, &argerr);
    printf("getparam %s pos=%u vt=%d: hr=%08lx argerr=%x result ", label, position, vt, (unsigned long)hr, argerr);
    print_variant(&v);
    printf("\n");
    if (SUCCEEDED(hr)) VariantClear(&v);
}

static void getparam(void) {
    VARIANT v[3];
    DISPID named[1] = {2};
    DISPPARAMS p = {v, named, 3, 1};
    UINT argerr = 0xEEEE;
    HRESULT hr;
    /* rgvarg[0] the named one (DISPID 2), then positional 1, 0. */
    V_VT(&v[0]) = VT_BSTR; V_BSTR(&v[0]) = SysAllocString(L"12");
    V_VT(&v[1]) = VT_I4; V_I4(&v[1]) = 70000;
    V_VT(&v[2]) = VT_R8; V_R8(&v[2]) = 2.5;
    getparam1("mixed", &p, 0, VT_I4);
    getparam1("mixed", &p, 1, VT_I4);
    getparam1("mixed", &p, 1, VT_I2);
    getparam1("mixed", &p, 2, VT_I4);
    getparam1("mixed", &p, 2, VT_BSTR);
    getparam1("mixed", &p, 3, VT_I4);
    getparam1("mixed", &p, 0, VT_DISPATCH);
    getparam1("mixed", &p, 0, VT_BSTR);
    getparam1("mixed", &p, 0, VT_VARIANT);
    /* The named one's DISPID taken as a position while positional ones
     * cover it: two positional (0, 1), one named 1. */
    named[0] = 1;
    getparam1("named over positional", &p, 1, VT_I4);
    p.cNamedArgs = 0;
    getparam1("all positional", &p, 0, VT_I4);
    getparam1("all positional", &p, 2, VT_I4);
    __try {
        hr = DispGetParam(NULL, 0, VT_I4, &v[1], &argerr);
        printf("getparam null params: hr=%08lx argerr=%x\n", (unsigned long)hr, argerr);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("getparam null params: exception %08lx\n", (unsigned long)GetExceptionCode());
    }
    SysFreeString(V_BSTR(&v[0]));
}

int main(void) {
    WCHAR temp[MAX_PATH];
    CoInitialize(NULL);
    GetTempPathW(MAX_PATH, temp);
    swprintf(path_a, MAX_PATH, L"%lsalib624.tlb", temp);
    swprintf(path_b, MAX_PATH, L"%lsblib624.tlb", temp);
    printf("oleaut624 %d-bit\n", (int)(sizeof(void *) * 8));
    disp();
    make_a();
    make_b();
    bindings();
    event();
    getparam();
    import();
    CoUninitialize();
    return 0;
}
