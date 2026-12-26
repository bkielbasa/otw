/* What Windows' C runtimes (msvcrt.dll, ucrtbase.dll, vcruntime140.dll)
 * answer for their C++ run-time exports (#2327): the classes exception,
 * bad_cast, bad_typeid, __non_rtti_object and type_info (their layout,
 * their vtables and run-time type information, what(), name(),
 * operator==, before()), __RTtypeid, __RTDynamicCast, __RTCastToVoid,
 * __unDName, the __std_type_info_ functions and the handler setters; and
 * for the C functions of #2328: _mbsncpy, _mbsncpy_s, _mbsnlen, the _l
 * multibyte forms, _mbccpy_s, __STRINGTOLD, _logb, _atof_l, _strnset_s,
 * _wcsnset_s, _wcsset_s.
 *
 * Each line is `section dll what: values`. A function the DLL does not
 * export prints `absent`. Addresses are printed as what they point at.
 *
 * cxx2327 SECTION DLL
 * cl /nologo /W3 /MT cxx2327.c dbghelp.lib   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dbghelp.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

static HMODULE crt;
static const char *dll, *sec;

/* A member function: `this` in ECX on x86 (as __fastcall with nothing in
 * EDX), the first argument on x64. */
#ifdef _WIN64
typedef void *(*M0)(void *);
typedef void *(*M1)(void *, void *);
typedef void *(*M2)(void *, void *, void *);
#define CALL0(f, t) ((M0)(f))(t)
#define CALL1(f, t, a) ((M1)(f))(t, (void *)(a))
#define CALL2(f, t, a, b) ((M2)(f))(t, (void *)(a), (void *)(b))
#else
typedef void *(__fastcall *M0)(void *, void *);
typedef void *(__fastcall *M1)(void *, void *, void *);
typedef void *(__fastcall *M2)(void *, void *, void *, void *);
#define CALL0(f, t) ((M0)(f))(t, 0)
#define CALL1(f, t, a) ((M1)(f))(t, 0, (void *)(a))
#define CALL2(f, t, a, b) ((M2)(f))(t, 0, (void *)(a), (void *)(b))
#endif

/* The decorated names, 32-bit and 64-bit. */
#ifdef _WIN64
#define N(x86, x64) x64
#else
#define N(x86, x64) x86
#endif

static void *get(const char *name)
{
    return (void *)GetProcAddress(crt, name);
}

static void *need(const char *name)
{
    void *p = get(name);
    if (!p)
        printf("%s %s %s: absent\n", sec, dll, name);
    return p;
}

typedef struct {
    void **vt;
    char *name;
    int do_free;
} Exception;

typedef struct {
    void **vt;
    char *name;
    char mangled[64];
} TypeInfo;

static void *vt_exception, *vt_bad_cast, *vt_bad_typeid, *vt_non_rtti, *vt_type_info;

static const char *vt_name(void *vt)
{
    if (!vt) return "NULL";
    if (vt == vt_exception) return "exception";
    if (vt == vt_bad_cast) return "bad_cast";
    if (vt == vt_bad_typeid) return "bad_typeid";
    if (vt == vt_non_rtti) return "__non_rtti_object";
    if (vt == vt_type_info) return "type_info";
    return "other";
}

static void show(const char *what, Exception *e, const char *given)
{
    printf("%s %s %s: vt=%s name=", sec, dll, what, vt_name(e->vt));
    if (!e->name)
        printf("NULL");
    else if ((uintptr_t)e->name == (uintptr_t)0x5A5A5A5A)
        printf("untouched");
    else
        printf("\"%s\" (%s)", e->name, e->name == given ? "the one given" : "its own");
    printf(" free=%d\n", e->do_free);
}

static void fill(Exception *e)
{
    e->vt = NULL;
    e->name = (char *)(uintptr_t)0x5A5A5A5A;
    e->do_free = 0x5A5A;
}

/* ── The exports ────────────────────────────────────────────────────── */

static void exports(void)
{
    BYTE *base = (BYTE *)crt;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
    IMAGE_EXPORT_DIRECTORY *ex = (IMAGE_EXPORT_DIRECTORY *)(base + dir.VirtualAddress);
    DWORD *names = (DWORD *)(base + ex->AddressOfNames);
    DWORD i;
    printf("%s %s count: %lu\n", sec, dll, ex->NumberOfNames);
    for (i = 0; i < ex->NumberOfNames; i++)
        printf("%s %s name: %s\n", sec, dll, (char *)(base + names[i]));
}

/* ── Run-time type information ──────────────────────────────────────── */

/* What is at `rva` (x64: from the DLL's base) or at the address (x86). */
static void *at(DWORD value)
{
#ifdef _WIN64
    return value ? (BYTE *)crt + value : NULL;
#else
    return (void *)(uintptr_t)value;
#endif
}

static void rtti(const char *what, void **vt)
{
    DWORD *locator, *hierarchy, *bases, n, i;
    TypeInfo *td;
    if (!vt)
        return;
    locator = (DWORD *)vt[-1];
    td = (TypeInfo *)at(locator[3]);
    hierarchy = (DWORD *)at(locator[4]);
    printf("%s %s rtti %s: signature=%lu offset=%lu cdoffset=%lu type=%s vt=%s spare=%s", sec, dll, what, locator[0],
           locator[1], locator[2], td->mangled, vt_name(td->vt), td->name ? "set" : "NULL");
#ifdef _WIN64
    printf(" self=%s", at(locator[5]) == (void *)locator ? "the locator" : "other");
#endif
    printf("\n");
    n = hierarchy[2];
    bases = (DWORD *)at(hierarchy[3]);
    printf("%s %s rtti %s hierarchy: signature=%lu attributes=%lu bases=%lu\n", sec, dll, what, hierarchy[0], hierarchy[1], n);
    for (i = 0; i < n && i < 8; i++) {
        DWORD *base = (DWORD *)at(bases[i]);
        TypeInfo *t = (TypeInfo *)at(base[0]);
        printf("%s %s rtti %s base %lu: type=%s contained=%lu mdisp=%ld pdisp=%ld vdisp=%ld attributes=%#lx hierarchy=%s\n", sec,
               dll, what, i, t->mangled, base[1], (long)base[2], (long)base[3], (long)base[4], base[5],
               at(base[6]) == (void *)hierarchy ? "the same" : "another");
    }
}

/* ── exception and the classes derived from it ──────────────────────── */

static void exception_class(void)
{
    void *ctor0 = need(N("??0exception@@QAE@XZ", "??0exception@@QEAA@XZ"));
    void *ctor = need(N("??0exception@@QAE@ABQBD@Z", "??0exception@@QEAA@AEBQEBD@Z"));
    void *ctor_keep = need(N("??0exception@@QAE@ABQBDH@Z", "??0exception@@QEAA@AEBQEBDH@Z"));
    void *copy = need(N("??0exception@@QAE@ABV0@@Z", "??0exception@@QEAA@AEBV0@@Z"));
    void *dtor = need(N("??1exception@@UAE@XZ", "??1exception@@UEAA@XZ"));
    void *assign = need(N("??4exception@@QAEAAV0@ABV0@@Z", "??4exception@@QEAAAEAV0@AEBV0@@Z"));
    void *what = need(N("?what@exception@@UBEPBDXZ", "?what@exception@@UEBAPEBDXZ"));
    void *scalar = get(N("??_Gexception@@UAEPAXI@Z", "??_Gexception@@UEAAPEAXI@Z"));
    void *vector = get(N("??_Eexception@@UAEPAXI@Z", "??_Eexception@@UEAAPEAXI@Z"));
    void *(__cdecl *op_new)(size_t) = (void *(__cdecl *)(size_t))get(N("??2@YAPAXI@Z", "??2@YAPEAX_K@Z"));
    static const char hello[] = "hello";
    const char *text = hello, *none = NULL;
    Exception a, b, *heap;
    void *r;

    printf("%s %s exception sizes: %u %u\n", sec, dll, (unsigned)sizeof(Exception), (unsigned)offsetof(Exception, do_free));
    printf("%s %s exception deleting destructors: scalar %s vector %s\n", sec, dll, scalar ? "exported" : "absent",
           vector ? "exported" : "absent");
    if (vt_exception) {
        void **vt = (void **)vt_exception;
        printf("%s %s exception vtable: [0]=%s [1]=%s\n", sec, dll,
               vt[0] == vector ? "vector deleting" : vt[0] == scalar ? "scalar deleting" : "other", vt[1] == what ? "what" : "other");
        rtti("exception", vt);
    }
    if (ctor0) {
        fill(&a);
        r = CALL0(ctor0, &a);
        show("exception()", &a, NULL);
        printf("%s %s exception() returns: %s\n", sec, dll, r == &a ? "this" : "other");
        if (what)
            printf("%s %s exception().what: \"%s\"\n", sec, dll, (char *)CALL0(what, &a));
    }
    if (!ctor)
        return;
    fill(&a);
    r = CALL1(ctor, &a, &text);
    show("exception(&text)", &a, hello);
    printf("%s %s exception(&text) returns: %s\n", sec, dll, r == &a ? "this" : "other");
    if (what) {
        r = CALL0(what, &a);
        printf("%s %s exception(&text).what: \"%s\" %s\n", sec, dll, (char *)r, r == a.name ? "its name" : "other");
    }
    if (copy) {
        fill(&b);
        r = CALL1(copy, &b, &a);
        show("copy of exception(&text)", &b, a.name);
        printf("%s %s copy returns: %s\n", sec, dll, r == &b ? "this" : "other");
        if (dtor) {
            r = CALL0(dtor, &b);
            printf("%s %s destructor: vt=%s name %s free=%d\n", sec, dll, vt_name(b.vt), b.name ? "kept" : "NULL", b.do_free);
        }
    }
    if (assign) {
        fill(&b);
        CALL0(ctor0 ? ctor0 : ctor, &b);
        r = CALL1(assign, &b, &a);
        show("assigned exception(&text)", &b, a.name);
        printf("%s %s assignment returns: %s\n", sec, dll, r == &b ? "this" : "other");
        r = CALL1(assign, &b, &b);
        show("assigned itself", &b, a.name);
        if (dtor)
            CALL0(dtor, &b);
    }
    if (dtor)
        CALL0(dtor, &a);
    fill(&a);
    CALL1(ctor, &a, &none);
    show("exception(&NULL)", &a, NULL);
    if (what)
        printf("%s %s exception(&NULL).what: \"%s\"\n", sec, dll, (char *)CALL0(what, &a));
    if (ctor_keep) {
        fill(&a);
        CALL2(ctor_keep, &a, &text, 1);
        show("exception(&text, 1)", &a, hello);
        fill(&a);
        CALL2(ctor_keep, &a, &text, 0);
        show("exception(&text, 0)", &a, hello);
        if (copy) {
            fill(&b);
            CALL1(copy, &b, &a);
            show("copy of exception(&text, 0)", &b, hello);
        }
        if (assign && ctor0) {
            fill(&b);
            CALL0(ctor0, &b);
            CALL1(assign, &b, &a);
            show("assigned exception(&text, 0)", &b, hello);
        }
    }
    /* The deleting destructor, through the vtable. */
    if (vt_exception && op_new) {
        fill(&a);
        CALL1(ctor, &a, &text);
        r = CALL1(a.vt[0], &a, 0);
        printf("%s %s vt[0](0): %s vt=%s\n", sec, dll, r == &a ? "this" : "other", vt_name(a.vt));
        heap = (Exception *)op_new(sizeof(Exception));
        CALL1(ctor, heap, &text);
        r = CALL1(heap->vt[0], heap, 1);
        printf("%s %s vt[0](1): %s\n", sec, dll, r == heap ? "this" : "other");
        /* An array of two, its count before it. */
        {
            size_t *block = (size_t *)op_new(sizeof(size_t) + 2 * sizeof(Exception));
            Exception *two = (Exception *)(block + 1);
            *block = 2;
            CALL1(ctor, &two[0], &text);
            CALL1(ctor, &two[1], &text);
            r = CALL1(two[0].vt[0], two, 2);
            printf("%s %s vt[0](2) of two: %s\n", sec, dll, r == two ? "the first" : r == block ? "the block" : "other");
            CALL1(ctor, &two[0], &text);
            CALL1(ctor, &two[1], &text);
            r = CALL1(two[0].vt[0], two, 3);
            printf("%s %s vt[0](3) of two: %s\n", sec, dll, r == two ? "the first" : r == block ? "the block" : "other");
        }
    }
}

static void derived(const char *class_name, void *vt, const char *x86_copy, const char *x64_copy, const char *x86_text,
                    const char *x64_text, const char *x86_dtor, const char *x64_dtor, const char *x86_assign,
                    const char *x64_assign, const char *x86_closure, const char *x64_closure, const char *x86_ref,
                    const char *x64_ref)
{
    void *copy = need(N(x86_copy, x64_copy)), *text_ctor = need(N(x86_text, x64_text));
    void *dtor = need(N(x86_dtor, x64_dtor)), *assign = need(N(x86_assign, x64_assign));
    void *closure = x86_closure ? need(N(x86_closure, x64_closure)) : NULL;
    void *ref_ctor = x86_ref ? need(N(x86_ref, x64_ref)) : NULL;
    void *what = get(N("?what@exception@@UBEPBDXZ", "?what@exception@@UEBAPEBDXZ"));
    static const char hello[] = "hello";
    const char *text = hello;
    Exception a, b;
    char label[96];
    void *r;

    (void)x64_copy; (void)x64_text; (void)x64_dtor; (void)x64_assign; (void)x64_closure; (void)x64_ref;
    (void)x86_copy; (void)x86_text; (void)x86_dtor; (void)x86_assign;
    if (vt) {
        void **table = (void **)vt;
        printf("%s %s %s vtable: [1]=%s\n", sec, dll, class_name, table[1] == what ? "exception's what" : "other");
        rtti(class_name, table);
    }
    if (!text_ctor)
        return;
    fill(&a);
    r = CALL1(text_ctor, &a, hello);
    sprintf(label, "%s(text)", class_name);
    show(label, &a, hello);
    printf("%s %s %s(text) returns: %s\n", sec, dll, class_name, r == &a ? "this" : "other");
    if (a.vt)
        printf("%s %s %s(text).what: \"%s\"\n", sec, dll, class_name, (char *)CALL0(a.vt[1], &a));
    if (copy) {
        fill(&b);
        CALL1(copy, &b, &a);
        sprintf(label, "copy of %s(text)", class_name);
        show(label, &b, a.name);
        if (dtor) {
            CALL0(dtor, &b);
            printf("%s %s %s destructor: vt=%s name %s free=%d\n", sec, dll, class_name, vt_name(b.vt), b.name ? "kept" : "NULL",
                   b.do_free);
        }
    }
    if (assign && copy) {
        fill(&b);
        CALL1(text_ctor, &b, "other");
        r = CALL1(assign, &b, &a);
        sprintf(label, "assigned %s(text)", class_name);
        show(label, &b, a.name);
        printf("%s %s %s assignment returns: %s\n", sec, dll, class_name, r == &b ? "this" : "other");
        if (dtor)
            CALL0(dtor, &b);
    }
    if (dtor)
        CALL0(dtor, &a);
    if (closure) {
        fill(&a);
        CALL0(closure, &a);
        sprintf(label, "%s default", class_name);
        show(label, &a, NULL);
    }
    if (ref_ctor) {
        fill(&a);
        CALL1(ref_ctor, &a, &text);
        sprintf(label, "%s(&text)", class_name);
        show(label, &a, hello);
    }
}

/* ── type_info ──────────────────────────────────────────────────────── */

static void make(TypeInfo *t, const char *mangled)
{
    t->vt = (void **)vt_type_info;
    t->name = NULL;
    strcpy(t->mangled, mangled);
}

static const char *const TYPES[] = {
    ".H", ".PAH", ".PBD", ".PEAH", ".PEBD", ".X", ".PAX", ".D", ".C", ".E", ".F", ".G", ".I", ".J", ".K", ".M", ".N", ".O",
    "._N", "._W", "._J", "._K", ".PAPAD", ".PBQBD", ".QAH", ".?AVtest1@@", ".?AUs@ns@@", ".?ATu@@", ".?AW4color@@",
    ".?AW4color@ns@@", ".PAVfoo@@", ".PEAVfoo@@", ".PBVfoo@@", ".?AVbad_cast@@", ".?AVinner@outer@ns@@", ".?AV?$vec@H@@",
    ".?AV?$map@HN@std@@", ".?AV?$basic_string@DU?$char_traits@D@std@@V?$allocator@D@2@@std@@", ".?AV?$pair@HH@std@@",
    ".?AV?$vec@V?$vec@H@@@@", ".P6AHH@Z", ".P6GXPAD@Z", ".P6AXXZ", ".P6AHHZZ", ".P6AXPAUs@@0@Z", ".$$BY02H", ".PAY02H",
    ".P8foo@@AEHH@Z", ".PQfoo@@H", ".?BVfoo@@", ".?CVfoo@@", ".?AVfoo@1@", ".?AV?$t@$0A@@@", ".?AV?$t@$09@@", ".?AV?$t@$0BA@@@",
    ".?AV?$t@$0?0@@", ".?AV?$t@PAH@@", ".PAPAVfoo@@", ".AAH", ".ABH", ".$$QAH", ".PCH", ".PDH", ".RAH", ".SAH", ".T", ".?AV",
    ".?AVfoo", ".", "", "x", ".?AVname with space@@", ".?AUlong_struct_name_that_goes_on@some_namespace@@",
};
#define TYPE_COUNT (sizeof(TYPES) / sizeof(TYPES[0]))

static void type_info_class(void)
{
    void *dtor = need(N("??1type_info@@UAE@XZ", "??1type_info@@UEAA@XZ"));
    void *eq = need(N("??8type_info@@QBEHABV0@@Z", "??8type_info@@QEBAHAEBV0@@Z"));
    void *ne = need(N("??9type_info@@QBEHABV0@@Z", "??9type_info@@QEBAHAEBV0@@Z"));
    void *before = need(N("?before@type_info@@QBEHABV1@@Z", "?before@type_info@@QEBAHAEBV1@@Z"));
    void *name = need(N("?name@type_info@@QBEPBDXZ", "?name@type_info@@QEBAPEBDXZ"));
    void *raw = need(N("?raw_name@type_info@@QBEPBDXZ", "?raw_name@type_info@@QEBAPEBDXZ"));
    void *scalar = get(N("??_Gtype_info@@UAEPAXI@Z", "??_Gtype_info@@UEAAPEAXI@Z"));
    void *vector = get(N("??_Etype_info@@UAEPAXI@Z", "??_Etype_info@@UEAAPEAXI@Z"));
    TypeInfo a, b;
    char *first, *second;
    size_t i;
    static const char *const PAIRS[][2] = {
        { ".?AVa@@", ".?AVa@@" }, { ".?AVa@@", ".?AVb@@" }, { ".?AVb@@", ".?AVa@@" }, { "X?AVa@@", ".?AVa@@" },
        { ".?AVa@@", ".?AVab@@" }, { ".H", ".I" }, { ".?AVB@@", ".?AVa@@" },
    };

    printf("%s %s type_info sizes: name at %u, mangled at %u\n", sec, dll, (unsigned)offsetof(TypeInfo, name),
           (unsigned)offsetof(TypeInfo, mangled));
    printf("%s %s type_info deleting destructors: scalar %s vector %s\n", sec, dll, scalar ? "exported" : "absent",
           vector ? "exported" : "absent");
    if (!vt_type_info || !name)
        return;
    {
        void **vt = (void **)vt_type_info;
        printf("%s %s type_info vtable: [0]=%s\n", sec, dll,
               vt[0] == vector ? "vector deleting" : vt[0] == scalar ? "scalar deleting" : "other");
        rtti("type_info", vt);
    }
    make(&a, ".?AVtest1@@");
    first = (char *)CALL0(name, &a);
    printf("%s %s name: \"%s\" kept=%s\n", sec, dll, first, a.name == first ? "in the object" : a.name ? "another" : "no");
    second = (char *)CALL0(name, &a);
    printf("%s %s name again: %s\n", sec, dll, second == first ? "the same string" : "another");
    if (raw)
        printf("%s %s raw_name: %s\n", sec, dll, CALL0(raw, &a) == (void *)a.mangled ? "the mangled name in the object" : "other");
    if (dtor) {
        CALL0(dtor, &a);
        printf("%s %s destructor: vt=%s name %s\n", sec, dll, vt_name(a.vt), a.name ? "kept" : "NULL");
        CALL0(dtor, &a);
        printf("%s %s destructor again: name %s\n", sec, dll, a.name ? "kept" : "NULL");
    }
    make(&a, ".?AVtest1@@");
    CALL0(name, &a);
    {
        void *r = CALL1(a.vt[0], &a, 0);
        printf("%s %s vt[0](0): %s name %s\n", sec, dll, r == &a ? "this" : "other", a.name ? "kept" : "NULL");
    }
    for (i = 0; i < sizeof(PAIRS) / sizeof(PAIRS[0]); i++) {
        make(&a, PAIRS[i][0]);
        make(&b, PAIRS[i][1]);
        printf("%s %s compare \"%s\" \"%s\": == %d != %d before %d\n", sec, dll, PAIRS[i][0], PAIRS[i][1],
               eq ? (int)(intptr_t)CALL1(eq, &a, &b) : -9, ne ? (int)(intptr_t)CALL1(ne, &a, &b) : -9,
               before ? (int)(intptr_t)CALL1(before, &a, &b) : -9);
    }
    make(&a, ".?AVa@@");
    printf("%s %s compare with itself: == %d != %d before %d\n", sec, dll, eq ? (int)(intptr_t)CALL1(eq, &a, &a) : -9,
           ne ? (int)(intptr_t)CALL1(ne, &a, &a) : -9, before ? (int)(intptr_t)CALL1(before, &a, &a) : -9);
    for (i = 0; i < TYPE_COUNT; i++) {
        char *text;
        make(&a, TYPES[i]);
        text = (char *)CALL0(name, &a);
        if (text)
            printf("%s %s name \"%s\" -> \"%s\"\n", sec, dll, TYPES[i], text);
        else
            printf("%s %s name \"%s\" -> NULL\n", sec, dll, TYPES[i]);
    }
}

/* ── __RTtypeid, __RTDynamicCast, __RTCastToVoid ────────────────────── */

static DWORD thrown_code;
static char thrown_what[128], thrown_type[64];

/* What was thrown: the exception's code and, of a C++ object, its type
 * and what() says. */
static int filter(EXCEPTION_POINTERS *info)
{
    EXCEPTION_RECORD *record = info->ExceptionRecord;
    thrown_code = record->ExceptionCode;
    thrown_what[0] = thrown_type[0] = 0;
    if (record->ExceptionCode == 0xE06D7363 && record->NumberParameters >= 3) {
        Exception *object = (Exception *)record->ExceptionInformation[1];
        DWORD *info_block = (DWORD *)record->ExceptionInformation[2];
#ifdef _WIN64
        BYTE *base = record->NumberParameters >= 4 ? (BYTE *)record->ExceptionInformation[3] : NULL;
        DWORD *list = (DWORD *)(base + info_block[3]);
        DWORD *first = (DWORD *)(base + list[1]);
        TypeInfo *type = (TypeInfo *)(base + first[1]);
#else
        DWORD *list = (DWORD *)(uintptr_t)info_block[3];
        DWORD *first = (DWORD *)(uintptr_t)list[1];
        TypeInfo *type = (TypeInfo *)(uintptr_t)first[1];
#endif
        strncpy(thrown_type, type->mangled, sizeof(thrown_type) - 1);
        strncpy(thrown_what, (char *)CALL0(object->vt[1], object), sizeof(thrown_what) - 1);
    }
    return EXCEPTION_EXECUTE_HANDLER;
}

static void *type_of_vtable(void *vt)
{
    DWORD *locator = (DWORD *)((void **)vt)[-1];
    return at(locator[3]);
}

static void run_time(void)
{
    void *(__cdecl *rt_typeid)(void *) = (void *(__cdecl *)(void *))need("__RTtypeid");
    void *(__cdecl *rt_cast)(void *, long, void *, void *, int) = (void *(__cdecl *)(void *, long, void *, void *, int))need("__RTDynamicCast");
    void *(__cdecl *rt_void)(void *) = (void *(__cdecl *)(void *))need("__RTCastToVoid");
    void *text_ctor = get(N("??0bad_cast@@QAE@PBD@Z", "??0bad_cast@@QEAA@PEBD@Z"));
    void *ctor0 = get(N("??0exception@@QAE@XZ", "??0exception@@QEAA@XZ"));
    Exception cast, plain;
    void *no_table[2] = { NULL, NULL };
    void *r;

    printf("%s %s has: vtables %d %d, constructors %d %d\n", sec, dll, !!vt_exception, !!vt_bad_cast, !!text_ctor, !!ctor0);
    if (!vt_exception || !vt_bad_cast || !text_ctor || !ctor0)
        return;
    CALL1(text_ctor, &cast, "x");
    CALL0(ctor0, &plain);
    if (rt_typeid) {
        TypeInfo *t = (TypeInfo *)rt_typeid(&cast);
        printf("%s %s __RTtypeid(bad_cast): %s %s\n", sec, dll, t->mangled, (void *)t == type_of_vtable(vt_bad_cast) ? "its descriptor" : "other");
        __try {
            r = rt_typeid(NULL);
            printf("%s %s __RTtypeid(NULL): returned %s\n", sec, dll, r ? "something" : "NULL");
        } __except (filter(GetExceptionInformation())) {
            printf("%s %s __RTtypeid(NULL): threw %#lx %s \"%s\"\n", sec, dll, thrown_code, thrown_type, thrown_what);
        }
        __try {
            r = rt_typeid(no_table);
            printf("%s %s __RTtypeid(no vtable): returned %s\n", sec, dll, r ? "something" : "NULL");
        } __except (filter(GetExceptionInformation())) {
            printf("%s %s __RTtypeid(no vtable): threw %#lx %s \"%s\"\n", sec, dll, thrown_code, thrown_type, thrown_what);
        }
    }
    if (rt_cast) {
        void *exception_type = type_of_vtable(vt_exception), *cast_type = type_of_vtable(vt_bad_cast);
        void *typeid_type = vt_bad_typeid ? type_of_vtable(vt_bad_typeid) : NULL;
        r = rt_cast(&cast, 0, cast_type, exception_type, 0);
        printf("%s %s cast bad_cast to exception: %s\n", sec, dll, r == &cast ? "the object" : r ? "other" : "NULL");
        r = rt_cast(&cast, 0, exception_type, cast_type, 0);
        printf("%s %s cast its exception to bad_cast: %s\n", sec, dll, r == &cast ? "the object" : r ? "other" : "NULL");
        r = rt_cast(&plain, 0, exception_type, cast_type, 0);
        printf("%s %s cast an exception to bad_cast: %s\n", sec, dll, r == &plain ? "the object" : r ? "other" : "NULL");
        if (typeid_type) {
            r = rt_cast(&cast, 0, exception_type, typeid_type, 0);
            printf("%s %s cast bad_cast to bad_typeid: %s\n", sec, dll, r == &cast ? "the object" : r ? "other" : "NULL");
        }
        r = rt_cast(NULL, 0, exception_type, cast_type, 0);
        printf("%s %s cast NULL: %s\n", sec, dll, r ? "other" : "NULL");
        __try {
            r = rt_cast(&plain, 0, exception_type, cast_type, 1);
            printf("%s %s cast a reference to an exception to bad_cast: returned %s\n", sec, dll, r ? "something" : "NULL");
        } __except (filter(GetExceptionInformation())) {
            printf("%s %s cast a reference to an exception to bad_cast: threw %#lx %s \"%s\"\n", sec, dll, thrown_code, thrown_type,
                   thrown_what);
        }
        __try {
            r = rt_cast(no_table, 0, exception_type, cast_type, 0);
            printf("%s %s cast no vtable: returned %s\n", sec, dll, r ? "something" : "NULL");
        } __except (filter(GetExceptionInformation())) {
            printf("%s %s cast no vtable: threw %#lx %s \"%s\"\n", sec, dll, thrown_code, thrown_type, thrown_what);
        }
    }
    if (rt_void) {
        r = rt_void(&cast);
        printf("%s %s __RTCastToVoid(bad_cast): %s\n", sec, dll, r == &cast ? "the object" : "other");
        __try {
            r = rt_void(NULL);
            printf("%s %s __RTCastToVoid(NULL): returned %s\n", sec, dll, r ? "something" : "NULL");
        } __except (filter(GetExceptionInformation())) {
            printf("%s %s __RTCastToVoid(NULL): threw %#lx %s \"%s\"\n", sec, dll, thrown_code, thrown_type, thrown_what);
        }
    }
}

/* ── The handler setters and the new mode ───────────────────────────── */

static void __cdecl handler_a(void) {}
static void __cdecl handler_b(void) {}
static int __cdecl new_handler(size_t size) { (void)size; return 0; }

static const char *which(void *p)
{
    return !p ? "NULL" : p == (void *)handler_a ? "a" : p == (void *)handler_b ? "b" : p == (void *)new_handler ? "new" : "other";
}

static void handlers(void)
{
    typedef void *(__cdecl *Set)(void *);
    typedef void *(__cdecl *Get)(void);
    typedef int (__cdecl *Mode)(int);
    typedef int (__cdecl *QueryMode)(void);
    Set set_terminate = (Set)get(N("?set_terminate@@YAP6AXXZP6AXXZ@Z", "?set_terminate@@YAP6AXXZP6AXXZ@Z"));
    Set set_unexpected = (Set)get(N("?set_unexpected@@YAP6AXXZP6AXXZ@Z", "?set_unexpected@@YAP6AXXZP6AXXZ@Z"));
    Set set_new = (Set)get(N("?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z", "?_set_new_handler@@YAP6AH_K@ZP6AH0@Z@Z"));
    Get query_new = (Get)get(N("?_query_new_handler@@YAP6AHI@ZXZ", "?_query_new_handler@@YAP6AH_K@ZXZ"));
    Mode set_mode = (Mode)get(N("?_set_new_mode@@YAHH@Z", "?_set_new_mode@@YAHH@Z"));
    QueryMode query_mode = (QueryMode)get(N("?_query_new_mode@@YAHXZ", "?_query_new_mode@@YAHXZ"));
    Set set_translator = (Set)get(N("?_set_se_translator@@YAP6AXIPAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z",
                                    "?_set_se_translator@@YAP6AXIPEAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z"));
    Set c_set_terminate = (Set)get("set_terminate"), c_set_unexpected = (Set)get("set_unexpected");
    Get get_terminate = (Get)get("_get_terminate"), get_unexpected = (Get)get("_get_unexpected");
    Set c_set_new = (Set)get("_set_new_handler");
    Get c_query_new = (Get)get("_query_new_handler");
    Mode c_set_mode = (Mode)get("_set_new_mode");
    QueryMode c_query_mode = (QueryMode)get("_query_new_mode");
    Set c_translator = (Set)get("_set_se_translator");

    if (!set_terminate) set_terminate = c_set_terminate;
    if (!set_unexpected) set_unexpected = c_set_unexpected;
    if (!set_new) set_new = c_set_new;
    if (!query_new) query_new = c_query_new;
    if (!set_mode) set_mode = c_set_mode;
    if (!query_mode) query_mode = c_query_mode;
    if (!set_translator) set_translator = c_translator;
    if (set_terminate) {
        printf("%s %s set_terminate(a): %s\n", sec, dll, which(set_terminate((void *)handler_a)));
        printf("%s %s set_terminate(b): %s\n", sec, dll, which(set_terminate((void *)handler_b)));
        if (get_terminate)
            printf("%s %s _get_terminate: %s\n", sec, dll, which(get_terminate()));
        printf("%s %s set_terminate(NULL): %s\n", sec, dll, which(set_terminate(NULL)));
        printf("%s %s set_terminate(NULL) again: %s\n", sec, dll, which(set_terminate(NULL)));
    } else
        printf("%s %s set_terminate: absent\n", sec, dll);
    if (set_unexpected) {
        printf("%s %s set_unexpected(a): %s\n", sec, dll, which(set_unexpected((void *)handler_a)));
        printf("%s %s set_unexpected(b): %s\n", sec, dll, which(set_unexpected((void *)handler_b)));
        if (get_unexpected)
            printf("%s %s _get_unexpected: %s\n", sec, dll, which(get_unexpected()));
        printf("%s %s set_unexpected(NULL): %s\n", sec, dll, which(set_unexpected(NULL)));
    } else
        printf("%s %s set_unexpected: absent\n", sec, dll);
    if (set_new) {
        if (query_new)
            printf("%s %s _query_new_handler at first: %s\n", sec, dll, which(query_new()));
        printf("%s %s _set_new_handler(new): %s\n", sec, dll, which(set_new((void *)new_handler)));
        if (query_new)
            printf("%s %s _query_new_handler: %s\n", sec, dll, which(query_new()));
        printf("%s %s _set_new_handler(NULL): %s\n", sec, dll, which(set_new(NULL)));
    } else
        printf("%s %s _set_new_handler: absent\n", sec, dll);
    if (set_mode) {
        int *error = get("_errno") ? ((int *(__cdecl *)(void))get("_errno"))() : NULL;
        if (query_mode)
            printf("%s %s _query_new_mode at first: %d\n", sec, dll, query_mode());
        printf("%s %s _set_new_mode(1): %d\n", sec, dll, set_mode(1));
        if (query_mode)
            printf("%s %s _query_new_mode: %d\n", sec, dll, query_mode());
        if (error)
            *error = 0;
        printf("%s %s _set_new_mode(2): %d errno %d\n", sec, dll, set_mode(2), error ? *error : -9);
        printf("%s %s _set_new_mode(0): %d\n", sec, dll, set_mode(0));
    } else
        printf("%s %s _set_new_mode: absent\n", sec, dll);
    if (set_translator) {
        printf("%s %s _set_se_translator(a): %s\n", sec, dll, which(set_translator((void *)handler_a)));
        printf("%s %s _set_se_translator(NULL): %s\n", sec, dll, which(set_translator(NULL)));
    } else
        printf("%s %s _set_se_translator: absent\n", sec, dll);
}

/* ── __unDName ──────────────────────────────────────────────────────── */

typedef char *(__cdecl *UnDName)(char *, const char *, int, void *(__cdecl *)(size_t), void (__cdecl *)(void *), unsigned short);

static int allocations, releases;

static void *__cdecl count_malloc(size_t size)
{
    allocations++;
    return malloc(size);
}

static void __cdecl count_free(void *p)
{
    releases++;
    free(p);
}

static const char *const SYMBOLS[] = {
    "?f@@YAHH@Z", "?g@@YGXPAD@Z", "?Method@Class@@QAEXXZ", "?Method@Class@@QEAAXXZ", "??0Class@@QAE@XZ", "??1Class@@UAE@XZ",
    "?x@@3HA", "?s@ns@@YAXPBD@Z", "??2@YAPAXI@Z", "??3@YAXPAX@Z", "??_7Class@@6B@", "?get@Box@@QBEHXZ", "?h@@YAXAAH@Z",
    "??$max@H@std@@YAHHH@Z", "??0exception@@QAE@ABQBD@Z", "??0exception@@QEAA@AEBQEBD@Z", "?what@exception@@UBEPBDXZ",
    "?what@exception@@UEBAPEBDXZ", "??8type_info@@QBEHABV0@@Z", "?name@type_info@@QEBAPEBDXZ", "??_Gexception@@UAEPAXI@Z",
    "??_Eexception@@UAEPAXI@Z", "??_Fbad_cast@@QAEXXZ", "??4exception@@QAEAAV0@ABV0@@Z", "?terminate@@YAXXZ",
    "?set_terminate@@YAP6AXXZP6AXXZ@Z", "?_set_se_translator@@YAP6AXIPAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z",
    "?_query_new_handler@@YAP6AHI@ZXZ", "??_R0?AVexception@@@8", "??_R1A@?0A@EA@exception@@8", "??_R2exception@@8",
    "??_R3exception@@8", "??_R4exception@@6B@", "?count@Class@@2HA", "?count@Class@@0HA", "?count@Class@@1HB", "?p@@3PAHA",
    "?p@@3PBDB", "?a@@3QAHA", "?f@Class@@SAHH@Z", "?f@Class@@MAEXXZ", "?f@Class@@AAEXXZ", "?f@Class@@IAEXXZ", "?f@@YIXH@Z",
    "?f@@YAXHZZ", "?f@@YAXPAUs@@0@Z", "?f@@YAXV?$vec@H@@0@Z", "?f@@YA?AVfoo@@XZ", "?f@@YAXW4color@@@Z", "?f@@YAX_N_W_J_K@Z",
    "?f@@YAXMNO@Z", "?f@@YAXCEFGIJK@Z", "?f@@YAXP6AHH@Z@Z", "?f@@YAXPAY02H@Z", "?f@@YAXQAH@Z", "?f@@YAXABV?$vec@H@@@Z",
    "?f@inner@outer@@YAXXZ", "??Hfoo@@QAE?AV0@ABV0@@Z", "??Bfoo@@QAEHXZ", "??Afoo@@QAEAAHH@Z", "??Rfoo@@QAEHH@Z",
    "??_Ufoo@@SAPAXI@Z", "??_Vfoo@@SAXPAX@Z", "??6@YAAAVostream@@AAV0@H@Z", "?f@@YAXPEAH@Z", "?f@@YAXAEBH@Z", "?f@@YAX$$QEAH@Z",
    "?f@@YAXPEIAH@Z", "?v@foo@@UEAAXXZ", "?f@?$t@H@@QAEXXZ", "??0?$t@H@@QAE@XZ", "??1?$t@H@@QAE@XZ", "?f@@YAXPAPAH@Z",
    "?f@@YAXPBQBH@Z", "?f@@YAXT@Z", "?f@@YAXUs@ns@@@Z", "?f@@YAXTu@@@Z", "?v@@3Vfoo@@A", "?v@@3PAVfoo@@A", "?v@@3P6AHH@ZA",
    "?v@@3QBHB", "?f@@YAXXZ", "?f@@YAHXZ", "?f@@YGHH@Z", "?f@@YQHH@Z", "?f@@YAXH@Z", "f", "_f@4", "@f@4", "?", "??", "?f",
    "?f@", "?f@@", "?f@@Y", "?f@@YA", "?f@@YAX", "", "?f@@YAXH", "??_C@_05CJBACGMB@hello?$AA@", "?$t@H@@", "??$t@H@@YAXXZ",
    "__imp_?f@@YAHH@Z", "??_EClass@@UAEPAXI@Z", "??_GClass@@UAEPAXI@Z", "??_DClass@@QAEXXZ", "??_8Class@@7B@",
    "??_9Class@@$BA@AE", "?f@@YAXPIAH@Z", "?f@@YAX_T@Z", "?f@@YAX_Z@Z", "?f@@$$FYAXXZ", "??__Ef@@YAXXZ", "??__Ff@@YAXXZ",
};
#define SYMBOL_COUNT (sizeof(SYMBOLS) / sizeof(SYMBOLS[0]))

static void show_name(const char *kind, unsigned flags, const char *name, const char *text)
{
    if (text)
        printf("%s %s %s %#06x \"%s\" -> \"%s\"\n", sec, dll, kind, flags, name, text);
    else
        printf("%s %s %s %#06x \"%s\" -> NULL\n", sec, dll, kind, flags, name);
}

static void undname(void)
{
    UnDName un = (UnDName)need("__unDName");
    static const unsigned short FLAGS[] = { 0, 0x2800, 0x2000, 0x0800, 0x1000, 0x0002, 0x0080, 0x0001, 0x0003, 0x007f, 0x8000, 0x4000, 0x0100,
                                            0x0200, 0x0400, 0x0008, 0x0010, 0x0020, 0x0040, 0x0004 };
    char out[512], other[512], *r;
    size_t i, k;

    if (!un)
        return;
    printf("%s %s __unDNameEx: %s\n", sec, dll, get("__unDNameEx") ? "exported" : "absent");
    /* Whole symbols with no flags, and where DBGHELP's UnDecorateSymbolName
     * says something else, that too. */
    for (i = 0; i < SYMBOL_COUNT; i++) {
        DWORD n;
        r = un(NULL, SYMBOLS[i], 0, count_malloc, count_free, 0);
        show_name("symbol", 0, SYMBOLS[i], r);
        other[0] = 0;
        SetLastError(0);
        n = UnDecorateSymbolName(SYMBOLS[i], other, sizeof(other), 0);
        if (!r || strcmp(r, other))
            printf("%s %s dbghelp \"%s\" -> %lu \"%s\"\n", sec, dll, SYMBOLS[i], n, other);
        if (r)
            count_free(r);
    }
    /* A few of them with each flag. */
    for (k = 1; k < sizeof(FLAGS) / sizeof(FLAGS[0]); k++) {
        static const char *const SOME[] = { "?Method@Class@@QEAAXXZ", "?get@Box@@QBEHXZ", "?s@ns@@YAXPBD@Z", "?count@Class@@2HA",
                                            "??_7Class@@6B@", "?f@@YAXP6AHH@Z@Z", "??0Class@@QAE@XZ", "?f@Class@@SAHH@Z",
                                            "?f@Class@@MAEXXZ", "?f@@YA?AVfoo@@XZ", "?f@@YAXPEAH@Z", "?v@@3PAVfoo@@A" };
        for (i = 0; i < sizeof(SOME) / sizeof(SOME[0]); i++) {
            r = un(NULL, SOME[i], 0, count_malloc, count_free, FLAGS[k]);
            show_name("symbol", FLAGS[k], SOME[i], r);
            if (r)
                count_free(r);
        }
    }
    /* Types alone, as type_info::name asks (the name after its dot). */
    for (i = 0; i < TYPE_COUNT; i++) {
        const char *name = TYPES[i][0] == '.' ? TYPES[i] + 1 : TYPES[i];
        static const unsigned short TYPE_FLAGS[] = { 0x2800, 0x2000, 0x2802, 0x3800 };
        for (k = 0; k < sizeof(TYPE_FLAGS) / sizeof(TYPE_FLAGS[0]); k++) {
            r = un(NULL, name, 0, count_malloc, count_free, TYPE_FLAGS[k]);
            show_name("type", TYPE_FLAGS[k], name, r);
            if (r)
                count_free(r);
        }
    }
    /* The buffer: given, too short, and the allocator's use. */
    allocations = releases = 0;
    memset(out, 'Z', sizeof(out));
    r = un(out, "?f@@YAHH@Z", sizeof(out), count_malloc, count_free, 0);
    printf("%s %s buffer given: %s \"%s\" allocations %d releases %d\n", sec, dll, r == out ? "the buffer" : r ? "another" : "NULL",
           r ? r : "", allocations, releases);
    allocations = releases = 0;
    r = un(NULL, "?f@@YAHH@Z", 0, count_malloc, count_free, 0);
    printf("%s %s no buffer: allocations %d releases %d\n", sec, dll, allocations, releases);
    if (r)
        count_free(r);
    for (k = 0; k < 4; k++) {
        static const int SIZES[] = { 1, 5, 18, 19 };
        memset(out, 'Z', 32);
        r = un(out, "?f@@YAHH@Z", SIZES[k], count_malloc, count_free, 0);
        out[31] = 0;
        printf("%s %s buffer of %d: %s bytes", sec, dll, SIZES[k], r == out ? "the buffer" : r ? "another" : "NULL");
        for (i = 0; i < 22; i++)
            printf(" %02x", (unsigned char)out[i]);
        printf("\n");
    }
    r = un(NULL, "?f@@YAHH@Z", 0, NULL, NULL, 0);
    printf("%s %s no allocator: %s\n", sec, dll, r ? "something" : "NULL");
    /* (No name at all, NULL, is an access violation in each of them.) */
}

/* ── __std_type_info_* ──────────────────────────────────────────────── */

typedef struct {
    const char *undecorated;
    char decorated[64];
} TypeData;

static void std_type_info(void)
{
    typedef const char *(__cdecl *Name)(TypeData *, SLIST_HEADER *);
    typedef int (__cdecl *Compare)(const TypeData *, const TypeData *);
    typedef size_t (__cdecl *Hash)(const TypeData *);
    typedef void (__cdecl *Destroy)(SLIST_HEADER *);
    Name name = (Name)need("__std_type_info_name");
    Compare compare = (Compare)need("__std_type_info_compare");
    Hash hash = (Hash)need("__std_type_info_hash");
    Destroy destroy = (Destroy)need("__std_type_info_destroy_list");
    SLIST_HEADER *head = (SLIST_HEADER *)_aligned_malloc(sizeof(SLIST_HEADER), MEMORY_ALLOCATION_ALIGNMENT);
    TypeData a, b;
    const char *first, *second;
    size_t i;
    static const char *const PAIRS[][2] = {
        { ".?AVa@@", ".?AVa@@" }, { ".?AVa@@", ".?AVb@@" }, { ".?AVb@@", ".?AVa@@" }, { "X?AVa@@", ".?AVa@@" },
        { ".?AVa@@", ".?AVab@@" }, { ".H", ".I" }, { ".?AVB@@", ".?AVa@@" }, { ".?AVa@@", ".?AVz@@" },
    };
    static const char *const HASHED[] = { ".H", ".?AVa@@", ".?AVtest1@@", ".?AVbad_cast@@", ".", "" };

    InitializeSListHead(head);
    if (name) {
        a.undecorated = NULL;
        strcpy(a.decorated, ".?AVtest1@@");
        first = name(&a, head);
        printf("%s %s name: \"%s\" kept=%s list=%u\n", sec, dll, first, a.undecorated == first ? "in the data" : a.undecorated ? "another" : "no",
               (unsigned)QueryDepthSList(head));
        {
            SLIST_ENTRY *node = RtlFirstEntrySList(head);
            printf("%s %s name's node: the string is %d bytes after it\n", sec, dll, (int)(first - (const char *)node));
        }
        second = name(&a, head);
        printf("%s %s name again: %s list=%u\n", sec, dll, second == first ? "the same string" : "another", (unsigned)QueryDepthSList(head));
        b.undecorated = NULL;
        strcpy(b.decorated, ".?AUs@ns@@");
        printf("%s %s name of another: \"%s\" list=%u\n", sec, dll, name(&b, head), (unsigned)QueryDepthSList(head));
        for (i = 0; i < TYPE_COUNT; i++) {
            TypeData t;
            const char *text;
            t.undecorated = NULL;
            strcpy(t.decorated, TYPES[i]);
            text = name(&t, head);
            if (text)
                printf("%s %s name \"%s\" -> \"%s\"\n", sec, dll, TYPES[i], text);
            else
                printf("%s %s name \"%s\" -> NULL\n", sec, dll, TYPES[i]);
        }
        if (destroy) {
            destroy(head);
            printf("%s %s destroy_list: list=%u\n", sec, dll, (unsigned)QueryDepthSList(head));
        }
    }
    if (compare) {
        for (i = 0; i < sizeof(PAIRS) / sizeof(PAIRS[0]); i++) {
            a.undecorated = b.undecorated = NULL;
            strcpy(a.decorated, PAIRS[i][0]);
            strcpy(b.decorated, PAIRS[i][1]);
            printf("%s %s compare \"%s\" \"%s\": %d\n", sec, dll, PAIRS[i][0], PAIRS[i][1], compare(&a, &b));
        }
        printf("%s %s compare with itself: %d\n", sec, dll, compare(&a, &a));
    }
    if (hash) {
        for (i = 0; i < sizeof(HASHED) / sizeof(HASHED[0]); i++) {
            a.undecorated = NULL;
            strcpy(a.decorated, HASHED[i]);
            printf("%s %s hash \"%s\": %#I64x\n", sec, dll, HASHED[i], (unsigned __int64)hash(&a));
        }
    }
}

/* ── The C functions of #2328 ───────────────────────────────────────── */

static void bytes(const char *what, const unsigned char *p, size_t count)
{
    size_t i;
    printf("%s %s %s:", sec, dll, what);
    for (i = 0; i < count; i++)
        printf(" %02x", p[i]);
    printf("\n");
}

static int *error_number(void)
{
    static int none;
    int *(__cdecl *p)(void) = (int *(__cdecl *)(void))get("_errno");
    return p ? p() : &none;
}

static void mbs(void)
{
    typedef unsigned char *(__cdecl *Ncpy)(unsigned char *, const unsigned char *, size_t);
    typedef int (__cdecl *NcpyS)(unsigned char *, size_t, const unsigned char *, size_t);
    typedef size_t (__cdecl *Nlen)(const unsigned char *, size_t);
    typedef int (__cdecl *CmpL)(const unsigned char *, const unsigned char *, void *);
    typedef unsigned (__cdecl *NextL)(const unsigned char *, void *);
    typedef int (__cdecl *CcpyS)(unsigned char *, size_t, int *, const unsigned char *);
    typedef int (__cdecl *SetCp)(int);
    typedef int (__cdecl *Trail)(const unsigned char *, const unsigned char *);
    Ncpy ncpy = (Ncpy)need("_mbsncpy"), nbcpy = (Ncpy)need("_mbsnbcpy");
    NcpyS ncpy_s = (NcpyS)need("_mbsncpy_s"), nbcpy_s = (NcpyS)need("_mbsnbcpy_s");
    Nlen nlen = (Nlen)need("_mbsnlen");
    CmpL cmp_l = (CmpL)need("_mbscmp_l");
    NextL next_l = (NextL)need("_mbsnextc_l");
    CcpyS ccpy_s = (CcpyS)need("_mbccpy_s");
    SetCp setmbcp = (SetCp)need("_setmbcp");
    Trail trail = (Trail)need("_ismbstrail"), lead = (Trail)need("_ismbslead");
    static const int PAGES[] = { 0, 932 };
    static const unsigned char s1[] = "a\x81\x40" "b\x82\xA0" "c";
    static const unsigned char s2[] = "ab\x81";
    static const unsigned char s3[] = "\x81\x40\x81\x40\x81\x40\x81\x40\x81\x40";
    unsigned char out[16];
    char label[96];
    size_t n, p, i;
    int r;

    for (p = 0; p < 2; p++) {
        if (setmbcp)
            setmbcp(PAGES[p]);
        if (ncpy) {
            for (n = 0; n <= 7; n++) {
                memset(out, 'x', sizeof(out));
                ncpy(out, s1, n);
                sprintf(label, "cp%d _mbsncpy s1 %u", PAGES[p], (unsigned)n);
                bytes(label, out, 12);
            }
            for (n = 0; n <= 4; n++) {
                memset(out, 'x', sizeof(out));
                ncpy(out, s2, n);
                sprintf(label, "cp%d _mbsncpy s2 %u", PAGES[p], (unsigned)n);
                bytes(label, out, 8);
            }
        }
        if (nbcpy) {
            for (n = 0; n <= 9; n++) {
                memset(out, 'x', sizeof(out));
                nbcpy(out, s1, n);
                sprintf(label, "cp%d _mbsnbcpy s1 %u", PAGES[p], (unsigned)n);
                bytes(label, out, 12);
            }
        }
        if (ncpy_s) {
            static const size_t SIZES[] = { 16, 8, 7, 4, 3, 2, 1, 0 };
            static const size_t COUNTS[] = { 0, 1, 2, 3, 5, 9, (size_t)-1 };
            for (i = 0; i < sizeof(SIZES) / sizeof(SIZES[0]); i++) {
                for (n = 0; n < sizeof(COUNTS) / sizeof(COUNTS[0]); n++) {
                    memset(out, 'x', sizeof(out));
                    *error_number() = 0;
                    r = ncpy_s(out, SIZES[i], s1, COUNTS[n]);
                    sprintf(label, "cp%d _mbsncpy_s size %d count %d: %d errno %d", PAGES[p], (int)SIZES[i], (int)COUNTS[n], r, *error_number());
                    bytes(label, out, 10);
                }
            }
            memset(out, 'x', sizeof(out));
            *error_number() = 0;
            r = ncpy_s(out, 8, s2, 3);
            sprintf(label, "cp%d _mbsncpy_s s2: %d errno %d", PAGES[p], r, *error_number());
            bytes(label, out, 8);
            *error_number() = 0;
            r = ncpy_s(NULL, 8, s1, 3);
            printf("%s %s cp%d _mbsncpy_s NULL destination: %d errno %d\n", sec, dll, PAGES[p], r, *error_number());
            memset(out, 'x', sizeof(out));
            *error_number() = 0;
            r = ncpy_s(out, 8, NULL, 3);
            sprintf(label, "cp%d _mbsncpy_s NULL source: %d errno %d", PAGES[p], r, *error_number());
            bytes(label, out, 4);
            *error_number() = 0;
            r = ncpy_s(NULL, 0, NULL, 0);
            printf("%s %s cp%d _mbsncpy_s nothing: %d errno %d\n", sec, dll, PAGES[p], r, *error_number());
        }
        if (nbcpy_s) {
            static const size_t COUNTS[] = { 0, 1, 2, 3, 5, 9, (size_t)-1 };
            for (n = 0; n < sizeof(COUNTS) / sizeof(COUNTS[0]); n++) {
                memset(out, 'x', sizeof(out));
                *error_number() = 0;
                r = nbcpy_s(out, 8, s1, COUNTS[n]);
                sprintf(label, "cp%d _mbsnbcpy_s size 8 count %d: %d errno %d", PAGES[p], (int)COUNTS[n], r, *error_number());
                bytes(label, out, 10);
            }
        }
        if (nlen) {
            printf("%s %s cp%d _mbsnlen s1:", sec, dll, PAGES[p]);
            for (n = 0; n <= 9; n++)
                printf(" %d", (int)nlen(s1, n));
            printf("\n%s %s cp%d _mbsnlen s2:", sec, dll, PAGES[p]);
            for (n = 0; n <= 4; n++)
                printf(" %d", (int)nlen(s2, n));
            printf("\n");
        }
        if (cmp_l) {
            printf("%s %s cp%d _mbscmp_l: %d %d %d %d\n", sec, dll, PAGES[p], cmp_l(s1, s1, NULL), cmp_l(s1, s2, NULL), cmp_l(s2, s1, NULL),
                   cmp_l((const unsigned char *)"\x81\x40", (const unsigned char *)"\x81\x41", NULL));
        }
        if (next_l)
            printf("%s %s cp%d _mbsnextc_l: %#x %#x %#x %#x\n", sec, dll, PAGES[p], next_l(s1, NULL), next_l(s1 + 1, NULL),
                   next_l(s2 + 2, NULL), next_l((const unsigned char *)"", NULL));
        if (ccpy_s) {
            static const size_t SIZES[] = { 4, 2, 1, 0 };
            for (i = 0; i < 4; i++) {
                int copied = -9;
                memset(out, 'x', sizeof(out));
                *error_number() = 0;
                r = ccpy_s(out, SIZES[i], &copied, s1 + 1);
                sprintf(label, "cp%d _mbccpy_s size %d: %d copied %d errno %d", PAGES[p], (int)SIZES[i], r, copied, *error_number());
                bytes(label, out, 4);
                copied = -9;
                memset(out, 'x', sizeof(out));
                *error_number() = 0;
                r = ccpy_s(out, SIZES[i], &copied, s1);
                sprintf(label, "cp%d _mbccpy_s one byte, size %d: %d copied %d errno %d", PAGES[p], (int)SIZES[i], r, copied, *error_number());
                bytes(label, out, 4);
            }
            {
                int copied = -9;
                memset(out, 'x', sizeof(out));
                *error_number() = 0;
                r = ccpy_s(out, 4, &copied, s2 + 2);
                sprintf(label, "cp%d _mbccpy_s a lead byte alone: %d copied %d errno %d", PAGES[p], r, copied, *error_number());
                bytes(label, out, 4);
                *error_number() = 0;
                r = ccpy_s(out, 4, NULL, s1);
                printf("%s %s cp%d _mbccpy_s no count: %d errno %d\n", sec, dll, PAGES[p], r, *error_number());
                copied = -9;
                *error_number() = 0;
                r = ccpy_s(NULL, 4, &copied, s1);
                printf("%s %s cp%d _mbccpy_s NULL destination: %d copied %d errno %d\n", sec, dll, PAGES[p], r, copied, *error_number());
                copied = -9;
                memset(out, 'x', sizeof(out));
                *error_number() = 0;
                r = ccpy_s(out, 4, &copied, NULL);
                sprintf(label, "cp%d _mbccpy_s NULL source: %d copied %d errno %d", PAGES[p], r, copied, *error_number());
                bytes(label, out, 4);
            }
        }
        if (trail && lead) {
            printf("%s %s cp%d _ismbstrail s3:", sec, dll, PAGES[p]);
            for (n = 0; n <= 10; n++)
                printf(" %d", trail(s3, s3 + n));
            printf("\n%s %s cp%d _ismbslead s3:", sec, dll, PAGES[p]);
            for (n = 0; n <= 10; n++)
                printf(" %d", lead(s3, s3 + n));
            printf("\n");
            /* Past the string's end, and before its start. */
            printf("%s %s cp%d _ismbstrail past the end: %d %d %d\n", sec, dll, PAGES[p], trail(s2, s2 + 3), trail(s2, s2 + 4),
                   trail(s1, s1 + 8));
            printf("%s %s cp%d _ismbslead past the end: %d %d %d\n", sec, dll, PAGES[p], lead(s2, s2 + 3), lead(s2, s2 + 4),
                   lead(s1, s1 + 8));
        }
    }
    if (setmbcp)
        setmbcp(0);
}

static void strings(void)
{
    typedef int (__cdecl *NsetS)(char *, size_t, int, size_t);
    typedef int (__cdecl *WNsetS)(WCHAR *, size_t, WCHAR, size_t);
    typedef int (__cdecl *WsetS)(WCHAR *, size_t, WCHAR);
    typedef int (__cdecl *SetS)(char *, size_t, int);
    typedef double (__cdecl *AtofL)(const char *, void *);
    typedef double (__cdecl *Logb)(double);
    NsetS nset_s = (NsetS)need("_strnset_s");
    WNsetS wnset_s = (WNsetS)need("_wcsnset_s");
    WsetS wset_s = (WsetS)need("_wcsset_s");
    SetS set_s = (SetS)need("_strset_s");
    AtofL atof_l = (AtofL)need("_atof_l");
    Logb logb = (Logb)need("_logb"), c_logb = (Logb)get("logb");
    char text[16], label[96];
    WCHAR wide[8];
    size_t i, k;
    int r;

    if (nset_s) {
        static const size_t SIZES[] = { 8, 6, 5, 3, 0 };
        static const size_t COUNTS[] = { 0, 2, 5, 9 };
        for (i = 0; i < 5; i++) {
            for (k = 0; k < 4; k++) {
                memcpy(text, "hello\0zzzz", 11);
                *error_number() = 0;
                r = nset_s(text, SIZES[i], '*', COUNTS[k]);
                sprintf(label, "_strnset_s size %d count %d: %d errno %d", (int)SIZES[i], (int)COUNTS[k], r, *error_number());
                bytes(label, (unsigned char *)text, 8);
            }
        }
        *error_number() = 0;
        r = nset_s(NULL, 8, '*', 2);
        printf("%s %s _strnset_s NULL: %d errno %d\n", sec, dll, r, *error_number());
        *error_number() = 0;
        r = nset_s(NULL, 0, '*', 0);
        printf("%s %s _strnset_s NULL, nothing: %d errno %d\n", sec, dll, r, *error_number());
    }
    if (set_s) {
        static const size_t SIZES[] = { 8, 6, 5, 3, 0 };
        for (i = 0; i < 5; i++) {
            memcpy(text, "hello\0zzzz", 11);
            *error_number() = 0;
            r = set_s(text, SIZES[i], '*');
            sprintf(label, "_strset_s size %d: %d errno %d", (int)SIZES[i], r, *error_number());
            bytes(label, (unsigned char *)text, 8);
        }
    }
    if (wnset_s) {
        static const size_t SIZES[] = { 6, 4, 3, 2, 0 };
        static const size_t COUNTS[] = { 0, 2, 3, 9 };
        for (i = 0; i < 5; i++) {
            for (k = 0; k < 4; k++) {
                memcpy(wide, L"abc\0zzz", 8 * sizeof(WCHAR));
                *error_number() = 0;
                r = wnset_s(wide, SIZES[i], L'*', COUNTS[k]);
                sprintf(label, "_wcsnset_s size %d count %d: %d errno %d", (int)SIZES[i], (int)COUNTS[k], r, *error_number());
                bytes(label, (unsigned char *)wide, 12);
            }
        }
        *error_number() = 0;
        r = wnset_s(NULL, 4, L'*', 2);
        printf("%s %s _wcsnset_s NULL: %d errno %d\n", sec, dll, r, *error_number());
    }
    if (wset_s) {
        static const size_t SIZES[] = { 6, 4, 3, 2, 0 };
        for (i = 0; i < 5; i++) {
            memcpy(wide, L"abc\0zzz", 8 * sizeof(WCHAR));
            *error_number() = 0;
            r = wset_s(wide, SIZES[i], L'*');
            sprintf(label, "_wcsset_s size %d: %d errno %d", (int)SIZES[i], r, *error_number());
            bytes(label, (unsigned char *)wide, 12);
        }
        *error_number() = 0;
        r = wset_s(NULL, 4, L'*');
        printf("%s %s _wcsset_s NULL: %d errno %d\n", sec, dll, r, *error_number());
    }
    if (atof_l) {
        static const char *const TEXTS[] = { "1.5", " 1.5x", "1e3", "1,5", "-0", "abc", "", "1e400", "0x10", "inf", ".5", "+2." };
        for (i = 0; i < sizeof(TEXTS) / sizeof(TEXTS[0]); i++) {
            double d;
            unsigned __int64 bits;
            *error_number() = 0;
            d = atof_l(TEXTS[i], NULL);
            memcpy(&bits, &d, 8);
            printf("%s %s _atof_l \"%s\": %016I64x errno %d\n", sec, dll, TEXTS[i], bits, *error_number());
        }
    }
    if (logb || c_logb) {
        static const unsigned __int64 VALUES[] = {
            0x3FF0000000000000ULL, 0x4000000000000000ULL, 0x4008000000000000ULL, 0x3FE0000000000000ULL, 0x0000000000000000ULL,
            0x8000000000000000ULL, 0xC020000000000000ULL, 0x7FF0000000000000ULL, 0xFFF0000000000000ULL, 0x7FF8000000000000ULL,
            0x7FF0000000000001ULL, 0x0000000000000001ULL, 0x000FFFFFFFFFFFFFULL, 0x0010000000000000ULL, 0x7FEFFFFFFFFFFFFFULL,
            0x4090000000000000ULL, 0x3F50000000000000ULL, 0x4024000000000000ULL,
        };
        for (i = 0; i < sizeof(VALUES) / sizeof(VALUES[0]); i++) {
            double d, out;
            unsigned __int64 result;
            memcpy(&d, &VALUES[i], 8);
            if (logb) {
                *error_number() = 0;
                out = logb(d);
                memcpy(&result, &out, 8);
                printf("%s %s _logb %016I64x: %016I64x errno %d\n", sec, dll, VALUES[i], result, *error_number());
            }
            if (c_logb) {
                *error_number() = 0;
                out = c_logb(d);
                memcpy(&result, &out, 8);
                printf("%s %s logb %016I64x: %016I64x errno %d\n", sec, dll, VALUES[i], result, *error_number());
            }
        }
    }
}

/* __STRINGTOLD(long double *value, char **end, const char *text, int flags). */
static void stringtold(void)
{
    typedef int (__cdecl *StringToLd)(unsigned char *, char **, const char *, int);
    StringToLd f = (StringToLd)need("__STRINGTOLD");
    static const char *const TEXTS[] = { "1", "1.5", "0", "-2", "1e400", "1e5000", "1e-5000", "abc", " 12x", "inf", "0x10", "", ".5",
                                         "+2.e1", "1d2", "123456789012345678901234567890", "-0", "1e", "1e+" };
    unsigned char out[16];
    size_t i;
    int flags;

    if (!f)
        return;
    for (flags = 0; flags <= 1; flags++) {
        for (i = 0; i < sizeof(TEXTS) / sizeof(TEXTS[0]); i++) {
            char *end = (char *)(uintptr_t)1;
            char label[96];
            int r;
            memset(out, 0x5A, sizeof(out));
            r = f(out, &end, TEXTS[i], flags);
            sprintf(label, "__STRINGTOLD \"%s\" flags %d: %#x end %d", TEXTS[i], flags, r,
                    end == (char *)(uintptr_t)1 ? -1 : (int)(end - TEXTS[i]));
            bytes(label, out, 12);
        }
    }
}

/* ── What #2329 needed: the locale structure, _Gettnames, the arguments
 *    with wildcards, the environment, __pioinfo, tmpnam ──────────────── */

typedef struct {
    int refcount;
    unsigned int lc_codepage;
    unsigned int lc_collate_cp;
    unsigned long lc_handle[6];
    struct { unsigned short language, country, codepage; } lc_id[6];
    struct { char *locale; WCHAR *wlocale; int *refcount; int *wrefcount; } lc_category[6];
    int lc_clike;
    int mb_cur_max;
    int *lconv_intl_refcount;
    int *lconv_num_refcount;
    int *lconv_mon_refcount;
    char **lconv;
    int *ctype1_refcount;
    unsigned short *ctype1;
    const unsigned short *pctype;
    const unsigned char *pclmap;
    const unsigned char *pcumap;
    char **lc_time_curr;
} LocInfo;

typedef struct {
    int refcount;
    int mbcodepage;
    int ismbcodepage;
    int mblcid;
    unsigned short mbulinfo[6];
    unsigned char mbctype[257];
    unsigned char mbcasemap[256];
} MbcInfo;

typedef struct {
    LocInfo *locinfo;
    MbcInfo *mbcinfo;
} Locale;

static void show_locale(const char *what, Locale *l)
{
    LocInfo *i;
    MbcInfo *m;
    int k;
    const unsigned short *(__cdecl *pctype_func)(void) = (const unsigned short *(__cdecl *)(void))get("__pctype_func");
    char **(__cdecl *lconv_func)(void) = (char **(__cdecl *)(void))get("localeconv");
    if (!l) {
        printf("%s %s %s: NULL\n", sec, dll, what);
        return;
    }
    i = l->locinfo;
    m = l->mbcinfo;
    printf("%s %s %s: refcount %d codepage %u collate %u clike %d mb_cur_max %d\n", sec, dll, what, i->refcount, i->lc_codepage,
           i->lc_collate_cp, i->lc_clike, i->mb_cur_max);
    for (k = 0; k < 6; k++) {
        printf("%s %s %s category %d: handle %#lx id %#x %#x %u locale ", sec, dll, what, k, i->lc_handle[k], i->lc_id[k].language,
               i->lc_id[k].country, i->lc_id[k].codepage);
        if (i->lc_category[k].locale)
            printf("\"%s\"", i->lc_category[k].locale);
        else
            printf("NULL");
        if (i->lc_category[k].wlocale)
            printf(" wide \"%ls\"", i->lc_category[k].wlocale);
        else
            printf(" wide NULL");
        printf(" refcount %s wrefcount %s\n", i->lc_category[k].refcount ? "set" : "NULL", i->lc_category[k].wrefcount ? "set" : "NULL");
    }
    printf("%s %s %s refcounts: intl %s num %s mon %s ctype1 %s\n", sec, dll, what, i->lconv_intl_refcount ? "set" : "NULL",
           i->lconv_num_refcount ? "set" : "NULL", i->lconv_mon_refcount ? "set" : "NULL", i->ctype1_refcount ? "set" : "NULL");
    printf("%s %s %s lconv: %s decimal \"%s\"\n", sec, dll, what,
           lconv_func && (void *)i->lconv == (void *)lconv_func() ? "localeconv's" : "another", i->lconv ? i->lconv[0] : "?");
    printf("%s %s %s ctype: ctype1 %s, pctype %d entries after it, %s; ['A'] %#x [' '] %#x [-1] %#x\n", sec, dll, what,
           i->ctype1 ? "set" : "NULL", i->ctype1 ? (int)(i->pctype - i->ctype1) : -1,
           pctype_func && i->pctype == pctype_func() ? "__pctype_func's" : "another", i->pctype['A'], i->pctype[' '], i->pctype[-1]);
    printf("%s %s %s maps: lower['A'] %#x lower[0xC0] %#x upper['a'] %#x upper[0xE0] %#x\n", sec, dll, what, i->pclmap['A'], i->pclmap[0xC0],
           i->pcumap['a'], i->pcumap[0xE0]);
    printf("%s %s %s time: \"%s\" \"%s\" \"%s\"\n", sec, dll, what, i->lc_time_curr[0], i->lc_time_curr[7], i->lc_time_curr[42]);
    printf("%s %s %s mbcinfo: refcount %d codepage %d ismbcodepage %d lcid %#x ulinfo %#x %#x %#x %#x %#x %#x type[0x81+1] %#x case['A'] %#x%s\n",
           sec, dll, what, m->refcount, m->mbcodepage, m->ismbcodepage, m->mblcid, m->mbulinfo[0], m->mbulinfo[1], m->mbulinfo[2],
           m->mbulinfo[3], m->mbulinfo[4], m->mbulinfo[5], m->mbctype[0x82], m->mbcasemap['A'],
           (void *)m->mbctype == get("_mbctype") ? " (the exported _mbctype)" : "");
}

static void locale_structure(void)
{
    Locale *(__cdecl *current)(void) = (Locale *(__cdecl *)(void))need("_get_current_locale");
    Locale *(__cdecl *create)(int, const char *) = (Locale *(__cdecl *)(int, const char *))need("_create_locale");
    void (__cdecl *release)(Locale *) = (void (__cdecl *)(Locale *))need("_free_locale");
    char *(__cdecl *set)(int, const char *) = (char *(__cdecl *)(int, const char *))need("setlocale");
    int (__cdecl *setmbcp)(int) = (int (__cdecl *)(int))get("_setmbcp");
    int (__cdecl *mb_cur_max)(void) = (int (__cdecl *)(void))get("___mb_cur_max_func");
    unsigned (__cdecl *codepage)(void) = (unsigned (__cdecl *)(void))get("___lc_codepage_func");
    Locale *a, *b, *c;
    static const char *const NAMES[] = { "C", "English", "English_United States.1252", "en-US", "Japanese_Japan.932", ".1252", "", "nothing",
                                         "German", "american", "en", "English_United States", "C.UTF-8", ".ACP", ".OCP", "english-us" };
    size_t k;

    printf("%s %s sizes: locinfo %u, mb_cur_max at %u, lconv at %u, pctype at %u, lc_time_curr at %u; mbcinfo %u, mbctype at %u, mbcasemap at %u\n",
           sec, dll, (unsigned)sizeof(LocInfo), (unsigned)offsetof(LocInfo, mb_cur_max), (unsigned)offsetof(LocInfo, lconv),
           (unsigned)offsetof(LocInfo, pctype), (unsigned)offsetof(LocInfo, lc_time_curr), (unsigned)sizeof(MbcInfo),
           (unsigned)offsetof(MbcInfo, mbctype), (unsigned)offsetof(MbcInfo, mbcasemap));
    if (!current || !create || !set || strcmp(dll, "msvcrt.dll")) {
        /* The names each runtime's setlocale and _create_locale take. */
        if (set && create)
            for (k = 0; k < sizeof(NAMES) / sizeof(NAMES[0]); k++) {
                char *r = set(0, NAMES[k]);
                c = create(0, NAMES[k]);
                printf("%s %s setlocale(LC_ALL, \"%s\"): %s%s%s, _create_locale %s\n", sec, dll, NAMES[k], r ? "\"" : "", r ? r : "NULL",
                       r ? "\"" : "", c ? "made" : "NULL");
            }
        return;
    }
    a = current();
    show_locale("current", a);
    b = current();
    printf("%s %s current again: %s, locinfo %s, refcount %d\n", sec, dll, a == b ? "the same object" : "another object",
           a->locinfo == b->locinfo ? "the same" : "another", b->locinfo->refcount);
    if (release) {
        release(b);
        printf("%s %s after _free_locale: refcount %d\n", sec, dll, a->locinfo->refcount);
    }
    c = create(0, "C");
    printf("%s %s _create_locale(LC_ALL, \"C\"): locinfo %s, mbcinfo %s, refcount %d\n", sec, dll,
           c->locinfo == a->locinfo ? "the current one" : "its own", c->mbcinfo == a->mbcinfo ? "the current one" : "its own",
           c->locinfo->refcount);
    show_locale("created C", c);
    c = create(0, "English_United States.1252");
    show_locale("created English", c);
    c = create(0, "Japanese_Japan.932");
    show_locale("created Japanese", c);
    printf("%s %s ___mb_cur_max_func %d ___lc_codepage_func %u\n", sec, dll, mb_cur_max ? mb_cur_max() : -9, codepage ? codepage() : 9);
    for (k = 0; k < sizeof(NAMES) / sizeof(NAMES[0]); k++) {
        char *r = set(0, NAMES[k]);
        c = create(0, NAMES[k]);
        printf("%s %s setlocale(LC_ALL, \"%s\"): %s%s%s, _create_locale %s\n", sec, dll, NAMES[k], r ? "\"" : "", r ? r : "NULL",
               r ? "\"" : "", c ? "made" : "NULL");
    }
    set(0, "English_United States.1252");
    show_locale("current after setlocale(English)", current());
    printf("%s %s ___mb_cur_max_func %d ___lc_codepage_func %u\n", sec, dll, mb_cur_max ? mb_cur_max() : -9, codepage ? codepage() : 9);
    set(0, "C");
    if (setmbcp) {
        setmbcp(932);
        show_locale("current after _setmbcp(932)", current());
        setmbcp(0);
    }
}

static void tnames(void)
{
    char **(__cdecl *gettnames)(void) = (char **(__cdecl *)(void))need("_Gettnames");
    size_t (__cdecl *msize)(void *) = (size_t (__cdecl *)(void *))need("_msize");
    void (__cdecl *release)(void *) = (void (__cdecl *)(void *))get("free");
    char **t, **again;
    int k;
    size_t size;

    if (!gettnames || !msize)
        return;
    t = gettnames();
    size = msize(t);
    printf("%s %s _Gettnames: a block of %u bytes\n", sec, dll, (unsigned)size);
    for (k = 0; k < 43; k++)
        printf("%s %s _Gettnames [%d]: \"%s\" at %d\n", sec, dll, k, t[k], (int)((char *)t[k] - (char *)t));
    {
        unsigned *after = (unsigned *)&t[43];
        printf("%s %s _Gettnames after the strings: %#x %#x %#x %#x\n", sec, dll, after[0], after[1], after[2], after[3]);
    }
    again = gettnames();
    printf("%s %s _Gettnames again: %s\n", sec, dll, again == t ? "the same block" : "another block");
    if (release) {
        release(t);
        release(again);
    }
}

/* The child: its arguments as the runtime splits them, with and without
 * wildcards. `folder` is printed as <D>. */
static void show_arg(const char *what, int index, const char *arg, const char *folder)
{
    size_t n = strlen(folder);
    if (!arg)
        printf("%s %s %s [%d]: NULL\n", sec, dll, what, index);
    else if (!_strnicmp(arg, folder, n))
        printf("%s %s %s [%d]: <D>%s\n", sec, dll, what, index, arg + n);
    else
        printf("%s %s %s [%d]: %s\n", sec, dll, what, index, arg);
}

static void wild_child(const char *folder)
{
    typedef int (__cdecl *MainArgs)(int *, char ***, char ***, int, int *);
    typedef int (__cdecl *Configure)(int);
    MainArgs mainargs = (MainArgs)get("__getmainargs");
    Configure configure = (Configure)get("_configure_narrow_argv");
    int *(__cdecl *p_argc)(void) = (int *(__cdecl *)(void))get("__p___argc");
    char ***(__cdecl *p_argv)(void) = (char ***(__cdecl *)(void))get("__p___argv");
    int expand, k;

    for (expand = 0; expand <= 1; expand++) {
        int argc = -9, new_mode = 0, r;
        char **argv = NULL, **env = NULL, label[32];
        sprintf(label, expand ? "expanded" : "plain");
        if (mainargs) {
            r = mainargs(&argc, &argv, &env, expand, &new_mode);
            printf("%s %s %s __getmainargs: %d argc %d\n", sec, dll, label, r, argc);
        } else if (configure && p_argc && p_argv) {
            r = configure(expand ? 2 : 1);
            argc = *p_argc();
            argv = *p_argv();
            printf("%s %s %s _configure_narrow_argv: %d argc %d\n", sec, dll, label, r, argc);
        } else
            return;
        for (k = 2; k <= argc && argv; k++)
            show_arg(label, k, argv[k], folder);
    }
}

static void wild(const char *self)
{
    char folder[MAX_PATH], path[MAX_PATH], line[4 * MAX_PATH];
    static const char *const FILES[] = { "b.txt", "a", "Zed", "test", "c d" };
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    size_t k;

    GetTempPathA(sizeof(folder), folder);
    strcat(folder, "cxx2327d");
    CreateDirectoryA(folder, NULL);
    for (k = 0; k < sizeof(FILES) / sizeof(FILES[0]); k++) {
        HANDLE h;
        sprintf(path, "%s\\%s", folder, FILES[k]);
        h = CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        if (h != INVALID_HANDLE_VALUE)
            CloseHandle(h);
    }
    sprintf(path, "%s\\sub", folder);
    CreateDirectoryA(path, NULL);
    sprintf(line, "\"%s\" wildchild %s %s %s\\* %s/* \"%s\\*\" %s\\b* nomatch* %s\\? %s\\*e* * %s\\t??t %s\\ZED %s\\c*", self, dll, folder,
            folder, folder, folder, folder, folder, folder, folder, folder, folder);
    memset(&si, 0, sizeof(si));
    si.cb = sizeof(si);
    if (CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, folder, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 20000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    } else
        printf("%s %s: no child (%lu)\n", sec, dll, GetLastError());
    for (k = 0; k < sizeof(FILES) / sizeof(FILES[0]); k++) {
        sprintf(path, "%s\\%s", folder, FILES[k]);
        DeleteFileA(path);
    }
    sprintf(path, "%s\\sub", folder);
    RemoveDirectoryA(path);
    RemoveDirectoryA(folder);
}

static int handler_calls;

static void __cdecl handler_counting(const WCHAR *a, const WCHAR *b, const WCHAR *c, unsigned d, uintptr_t e)
{
    (void)a; (void)b; (void)c; (void)d; (void)e;
    handler_calls++;
}

/* Where `value` lies: in one of the list's strings, after its `=`. */
static const char *inside(char **list, const char *value, const char *name)
{
    size_t n = strlen(name);
    int k;
    if (!list || !value)
        return "no";
    for (k = 0; list[k]; k++)
        if (value == list[k] + n + 1 && !strncmp(list[k], name, n) && list[k][n] == '=')
            return "in the list's string";
    return "elsewhere";
}

static int count_list(char **list)
{
    int k = 0;
    if (!list)
        return -1;
    while (list[k])
        k++;
    return k;
}

static void environment(void)
{
    typedef int (__cdecl *PutEnv)(const char *);
    typedef int (__cdecl *PutEnvS)(const char *, const char *);
    typedef int (__cdecl *WPutEnv)(const WCHAR *);
    typedef int (__cdecl *WPutEnvS)(const WCHAR *, const WCHAR *);
    typedef char *(__cdecl *GetEnv)(const char *);
    typedef WCHAR *(__cdecl *WGetEnv)(const WCHAR *);
    typedef int (__cdecl *GetEnvS)(size_t *, char *, size_t, const char *);
    typedef void *(__cdecl *Pointer)(void);
    typedef void (__cdecl *SetHandler)(void *);
    PutEnv put = (PutEnv)need("_putenv");
    PutEnvS put_s = (PutEnvS)need("_putenv_s");
    WPutEnv wput = (WPutEnv)need("_wputenv");
    WPutEnvS wput_s = (WPutEnvS)need("_wputenv_s");
    GetEnv get_env = (GetEnv)need("getenv");
    WGetEnv wget_env = (WGetEnv)need("_wgetenv");
    GetEnvS get_s = (GetEnvS)need("getenv_s");
    Pointer p_environ = (Pointer)get("__p__environ"), p_wenviron = (Pointer)get("__p__wenviron");
    Pointer p_initenv = (Pointer)get("__p___initenv");
    char ***environ_at = p_environ ? (char ***)p_environ() : (char ***)get("_environ");
    WCHAR ***wenviron_at = p_wenviron ? (WCHAR ***)p_wenviron() : (WCHAR ***)get("_wenviron");
    char ***initenv_at = p_initenv ? (char ***)p_initenv() : (char ***)get("__initenv");
    SetHandler set_handler = (SetHandler)get("_set_invalid_parameter_handler");
    char buffer[64], *value;
    size_t length;
    int r, before;

    printf("%s %s __p__environ %s, __p__wenviron %s, _environ %s, _wenviron %s, __initenv %s\n", sec, dll, p_environ ? "exported" : "absent",
           p_wenviron ? "exported" : "absent", get("_environ") ? "exported" : "absent", get("_wenviron") ? "exported" : "absent",
           get("__initenv") ? "exported" : "absent");
    if (!put || !get_env || !environ_at)
        return;
    if (set_handler)
        set_handler((void *)handler_counting);
    printf("%s %s at first: _environ %s, _wenviron %s, __initenv %s\n", sec, dll, *environ_at ? "a list" : "NULL",
           wenviron_at ? (*wenviron_at ? "a list" : "NULL") : "absent",
           initenv_at ? (*initenv_at == *environ_at ? "the same list" : *initenv_at ? "another list" : "NULL") : "absent");
    before = count_list(*environ_at);
    r = put("otw_cat=dog");
    value = get_env("otw_cat");
    printf("%s %s _putenv(\"otw_cat=dog\"): %d; getenv \"%s\" %s; the list grew by %d; __initenv %s\n", sec, dll, r, value ? value : "NULL",
           inside(*environ_at, value, "otw_cat"), count_list(*environ_at) - before,
           initenv_at ? (*initenv_at == *environ_at ? "the same list" : "another list") : "absent");
    printf("%s %s the system sees it: %lu\n", sec, dll, GetEnvironmentVariableA("otw_cat", buffer, sizeof(buffer)));
    value = get_env("OTW_CAT");
    printf("%s %s getenv in capitals: %s\n", sec, dll, value ? value : "NULL");
    r = put("otw_cat=bird");
    value = get_env("otw_cat");
    printf("%s %s set again: %d \"%s\" %s; the list grew by %d\n", sec, dll, r, value ? value : "NULL", inside(*environ_at, value, "otw_cat"),
           count_list(*environ_at) - before);
    SetEnvironmentVariableA("otw_cat", "fish");
    value = get_env("otw_cat");
    printf("%s %s after SetEnvironmentVariable(\"otw_cat\", \"fish\"): getenv \"%s\"\n", sec, dll, value ? value : "NULL");
    SetEnvironmentVariableA("otw_new", "1");
    value = get_env("otw_new");
    printf("%s %s a variable the system got: getenv %s\n", sec, dll, value ? value : "NULL");
    if (get_s) {
        length = 99;
        memset(buffer, 'x', sizeof(buffer));
        r = get_s(&length, buffer, sizeof(buffer), "otw_new");
        buffer[63] = 0;
        printf("%s %s getenv_s of it: %d length %u \"%.8s\"\n", sec, dll, r, (unsigned)length, buffer);
        length = 99;
        memset(buffer, 'x', sizeof(buffer));
        r = get_s(&length, buffer, sizeof(buffer), "otw_cat");
        buffer[63] = 0;
        printf("%s %s getenv_s: %d length %u \"%.8s\"\n", sec, dll, r, (unsigned)length, buffer);
        length = 99;
        memset(buffer, 'x', sizeof(buffer));
        handler_calls = 0;
        *error_number() = 0;
        r = get_s(&length, buffer, 2, "otw_cat");
        printf("%s %s getenv_s, a buffer of 2: %d length %u first byte %#x handler %d errno %d\n", sec, dll, r, (unsigned)length,
               (unsigned char)buffer[0], handler_calls, *error_number());
        length = 99;
        r = get_s(&length, NULL, 0, "otw_cat");
        printf("%s %s getenv_s, no buffer: %d length %u\n", sec, dll, r, (unsigned)length);
        length = 99;
        memset(buffer, 'x', sizeof(buffer));
        r = get_s(&length, buffer, sizeof(buffer), "otw_none");
        printf("%s %s getenv_s, no such variable: %d length %u first byte %#x\n", sec, dll, r, (unsigned)length, (unsigned char)buffer[0]);
        handler_calls = 0;
        *error_number() = 0;
        r = get_s(NULL, buffer, sizeof(buffer), "otw_cat");
        printf("%s %s getenv_s, no length: %d handler %d errno %d\n", sec, dll, r, handler_calls, *error_number());
        handler_calls = 0;
        length = 99;
        r = get_s(&length, buffer, sizeof(buffer), NULL);
        printf("%s %s getenv_s, no name: %d length %u handler %d\n", sec, dll, r, (unsigned)length, handler_calls);
    }
    r = put("otw_cat=");
    value = get_env("otw_cat");
    printf("%s %s _putenv(\"otw_cat=\"): %d; getenv %s; the list grew by %d; the system sees it: %lu\n", sec, dll, r, value ? value : "NULL",
           count_list(*environ_at) - before, GetEnvironmentVariableA("otw_cat", buffer, sizeof(buffer)));
    printf("%s %s _putenv(\"otw_cat=\") again: %d\n", sec, dll, put("otw_cat="));
    *error_number() = 0;
    printf("%s %s _putenv(\"=\"): %d", sec, dll, put("="));
    printf(" (\"=dog\"): %d", put("=dog"));
    printf(" (\"otw_cat\"): %d", put("otw_cat"));
    printf(" (\"\"): %d", put(""));
    handler_calls = 0;
    printf(" (NULL): %d handler %d errno %d\n", put(NULL), handler_calls, *error_number());
    if (put_s) {
        static const char *const CASES[][2] = { { NULL, "dog" }, { "", "dog" }, { "=", "dog" }, { "otw_cat", NULL }, { "otw=cat", "dog" },
                                               { "otw_cat", "dog" }, { "otw_cat", "" }, { "otw_cat", "" } };
        size_t k;
        for (k = 0; k < sizeof(CASES) / sizeof(CASES[0]); k++) {
            handler_calls = 0;
            *error_number() = 0;
            r = put_s(CASES[k][0], CASES[k][1]);
            value = get_env("otw_cat");
            printf("%s %s _putenv_s(%s, %s): %d handler %d errno %d; otw_cat %s\n", sec, dll, CASES[k][0] ? CASES[k][0] : "NULL",
                   CASES[k][1] ? CASES[k][1] : "NULL", r, handler_calls, *error_number(), value ? value : "NULL");
        }
    }
    if (wenviron_at && wget_env && wput) {
        WCHAR *wide;
        printf("%s %s before a wide call: _wenviron %s\n", sec, dll, *wenviron_at ? "a list" : "NULL");
        put("otw_cat=dog");
        wide = wget_env(L"otw_cat");
        printf("%s %s _wgetenv: %ls; _wenviron %s\n", sec, dll, wide ? wide : L"NULL", *wenviron_at ? "a list" : "NULL");
        r = wput(L"otw_wide=1");
        value = get_env("otw_wide");
        printf("%s %s _wputenv: %d; getenv %s; _wenviron %s\n", sec, dll, r, value ? value : "NULL", *wenviron_at ? "a list" : "NULL");
        r = put("otw_narrow=2");
        wide = wget_env(L"otw_narrow");
        printf("%s %s _putenv then _wgetenv: %ls\n", sec, dll, wide ? wide : L"NULL");
        if (wput_s) {
            handler_calls = 0;
            r = wput_s(NULL, L"dog");
            printf("%s %s _wputenv_s(NULL, dog): %d handler %d", sec, dll, r, handler_calls);
            handler_calls = 0;
            r = wput_s(L"", L"dog");
            printf(" (\"\", dog): %d handler %d", r, handler_calls);
            handler_calls = 0;
            r = wput_s(L"otw_cat", NULL);
            printf(" (otw_cat, NULL): %d handler %d\n", r, handler_calls);
        }
    }
}

static void ioinfo(void)
{
    BYTE ***table_at = (BYTE ***)need("__pioinfo");
    int (__cdecl *open_file)(const char *, int, int) = (int (__cdecl *)(const char *, int, int))need("_open");
    int (__cdecl *close_file)(int) = (int (__cdecl *)(int))need("_close");
    intptr_t (__cdecl *handle_of)(int) = (intptr_t (__cdecl *)(int))need("_get_osfhandle");
    int (__cdecl *make_pipe)(int *, unsigned, int) = (int (__cdecl *)(int *, unsigned, int))get("_pipe");
    int (__cdecl *open_handle)(intptr_t, int) = (int (__cdecl *)(intptr_t, int))get("_open_osfhandle");
    char path[MAX_PATH];
    BYTE **table;
    int a, b, k, size = 0, fds[2];
    static const struct { const char *what; int flags; } MODES[] = {
        { "text", 0x4101 }, { "binary", 0x8101 }, { "append", 0x8109 }, { "read only binary", 0x8000 }, { "wide text", 0x10101 },
        { "no inherit", 0x8181 },
    };

    if (!table_at || !open_file || !handle_of)
        return;
    table = (BYTE **)table_at;
    GetTempPathA(sizeof(path), path);
    strcat(path, "cxx2327.tmp");
    a = open_file(path, 0x8101, 0x180);
    b = open_file(path, 0x8000, 0x180);
    printf("%s %s two files: %d %d; blocks: [0] %s [1] %s\n", sec, dll, a, b, table[0] ? "set" : "NULL", table[1] ? "set" : "NULL");
    if (a >= 0 && b == a + 1) {
        /* An entry's size: how far the second file's handle is from the first's. */
        BYTE *first = table[0], *entry_a = NULL;
        intptr_t ha = handle_of(a), hb = handle_of(b);
        for (k = 0; k < 0x400; k++)
            if (!memcmp(first + k, &ha, sizeof(ha))) {
                entry_a = first + k;
                break;
            }
        if (entry_a) {
            for (k = 1; k < 0x200; k++)
                if (!memcmp(entry_a + k, &hb, sizeof(hb))) {
                    size = k;
                    break;
                }
            printf("%s %s an entry: %d bytes; file %d's is %d bytes into the block\n", sec, dll, size, a, (int)(entry_a - first));
        }
    }
    if (a >= 0) close_file(a);
    if (b >= 0) close_file(b);
    if (!size)
        return;
    for (k = 0; k < 3; k++) {
        BYTE *entry = table[0] + k * size;
        printf("%s %s standard %d: handle %s flags %#x pipe byte %#x\n", sec, dll, k,
               *(intptr_t *)entry == handle_of(k) ? "_get_osfhandle's" : "another", entry[sizeof(intptr_t)], entry[sizeof(intptr_t) + 1]);
    }
    for (k = 0; k < (int)(sizeof(MODES) / sizeof(MODES[0])); k++) {
        int fd = open_file(path, MODES[k].flags, 0x180), j;
        BYTE *entry;
        if (fd < 0) {
            printf("%s %s %s: not opened\n", sec, dll, MODES[k].what);
            continue;
        }
        entry = table[fd >> 5] + (fd & 31) * size;
        printf("%s %s %s: flags %#x pipe byte %#x; after the lock:", sec, dll, MODES[k].what, entry[sizeof(intptr_t)], entry[sizeof(intptr_t) + 1]);
        for (j = size - 16; j < size; j++)
            printf(" %02x", entry[j]);
        printf("\n");
        close_file(fd);
        printf("%s %s %s closed: handle %#x flags %#x\n", sec, dll, MODES[k].what, (unsigned)*(intptr_t *)entry, entry[sizeof(intptr_t)]);
    }
    if (make_pipe && make_pipe(fds, 256, 0x8000) == 0) {
        BYTE *entry = table[fds[0] >> 5] + (fds[0] & 31) * size;
        printf("%s %s a pipe's reading end: flags %#x pipe byte %#x\n", sec, dll, entry[sizeof(intptr_t)], entry[sizeof(intptr_t) + 1]);
        close_file(fds[0]);
        close_file(fds[1]);
    }
    if (open_handle) {
        *error_number() = 0;
        k = open_handle((intptr_t)INVALID_HANDLE_VALUE, 0);
        printf("%s %s _open_osfhandle(INVALID_HANDLE_VALUE): %d errno %d\n", sec, dll, k, *error_number());
        *error_number() = 0;
        k = open_handle(0, 0);
        printf("%s %s _open_osfhandle(0): %d errno %d\n", sec, dll, k, *error_number());
        *error_number() = 0;
        k = open_handle((intptr_t)0x12345678, 0);
        printf("%s %s _open_osfhandle(a number that is no handle): %d errno %d\n", sec, dll, k, *error_number());
        if (k >= 0)
            close_file(k);
    }
    {
        BYTE **bad = (BYTE **)get("__badioinfo");
        printf("%s %s __badioinfo: %s\n", sec, dll, bad ? "exported" : "absent");
        if (bad)
            printf("%s %s __badioinfo: handle %#x flags %#x\n", sec, dll, (unsigned)*(intptr_t *)bad, ((BYTE *)bad)[sizeof(intptr_t)]);
    }
    DeleteFileA(path);
}

static void temporary(void)
{
    char *(__cdecl *tmpnam_f)(char *) = (char *(__cdecl *)(char *))need("tmpnam");
    char buffer[MAX_PATH];
    int k;
    if (!tmpnam_f)
        return;
    printf("%s %s process %lu (%#lx)\n", sec, dll, GetCurrentProcessId(), GetCurrentProcessId());
    for (k = 0; k < 40; k++) {
        char *name = tmpnam_f(k % 2 ? buffer : NULL);
        if (k < 4 || k > 30)
            printf("%s %s tmpnam %d: %s\n", sec, dll, k, name ? name : "NULL");
    }
}

typedef void (__cdecl *Handler)(const WCHAR *, const WCHAR *, const WCHAR *, unsigned, uintptr_t);

static void __cdecl handler_quiet(const WCHAR *a, const WCHAR *b, const WCHAR *c, unsigned d, uintptr_t e)
{
    (void)a; (void)b; (void)c; (void)d; (void)e;
}

int main(int argc, char **argv)
{
    typedef Handler (__cdecl *SetHandler)(Handler);
    SetHandler set;
    if (argc < 3) {
        printf("usage: cxx2327 exports|classes|typeinfo|runtime|handlers|undname|stdtypeinfo|mbs|strings|stringtold|locale|tnames|wild|"
               "environment|ioinfo|temporary DLL\n");
        return 2;
    }
    sec = argv[1];
    dll = argv[2];
    crt = LoadLibraryA(dll);
    if (!crt) {
        printf("%s %s: not loaded\n", sec, dll);
        return 3;
    }
    setvbuf(stdout, NULL, _IONBF, 0);
    set = (SetHandler)GetProcAddress(crt, "_set_invalid_parameter_handler");
    if (set)
        set(handler_quiet);
    vt_exception = get("??_7exception@@6B@");
    vt_bad_cast = get("??_7bad_cast@@6B@");
    vt_bad_typeid = get("??_7bad_typeid@@6B@");
    vt_non_rtti = get("??_7__non_rtti_object@@6B@");
    vt_type_info = get("??_7type_info@@6B@");
    /* MSVCRT.DLL does not export type_info's vtable: the one its own type
     * descriptors have. */
    if (!vt_type_info && vt_exception)
        vt_type_info = ((TypeInfo *)type_of_vtable(vt_exception))->vt;
    if (!strcmp(sec, "exports")) exports();
    else if (!strcmp(sec, "classes")) {
        printf("%s %s vtables: exception %s bad_cast %s bad_typeid %s __non_rtti_object %s type_info %s\n", sec, dll,
               vt_exception ? "exported" : "absent", vt_bad_cast ? "exported" : "absent", vt_bad_typeid ? "exported" : "absent",
               vt_non_rtti ? "exported" : "absent", vt_type_info ? "exported" : "absent");
        exception_class();
        derived("bad_cast", vt_bad_cast, "??0bad_cast@@QAE@ABV0@@Z", "??0bad_cast@@QEAA@AEBV0@@Z", "??0bad_cast@@QAE@PBD@Z",
                "??0bad_cast@@QEAA@PEBD@Z", "??1bad_cast@@UAE@XZ", "??1bad_cast@@UEAA@XZ", "??4bad_cast@@QAEAAV0@ABV0@@Z",
                "??4bad_cast@@QEAAAEAV0@AEBV0@@Z", "??_Fbad_cast@@QAEXXZ", "??_Fbad_cast@@QEAAXXZ", "??0bad_cast@@QAE@ABQBD@Z",
                "??0bad_cast@@QEAA@AEBQEBD@Z");
        derived("bad_typeid", vt_bad_typeid, "??0bad_typeid@@QAE@ABV0@@Z", "??0bad_typeid@@QEAA@AEBV0@@Z", "??0bad_typeid@@QAE@PBD@Z",
                "??0bad_typeid@@QEAA@PEBD@Z", "??1bad_typeid@@UAE@XZ", "??1bad_typeid@@UEAA@XZ", "??4bad_typeid@@QAEAAV0@ABV0@@Z",
                "??4bad_typeid@@QEAAAEAV0@AEBV0@@Z", "??_Fbad_typeid@@QAEXXZ", "??_Fbad_typeid@@QEAAXXZ", NULL, NULL);
        derived("__non_rtti_object", vt_non_rtti, "??0__non_rtti_object@@QAE@ABV0@@Z", "??0__non_rtti_object@@QEAA@AEBV0@@Z",
                "??0__non_rtti_object@@QAE@PBD@Z", "??0__non_rtti_object@@QEAA@PEBD@Z", "??1__non_rtti_object@@UAE@XZ",
                "??1__non_rtti_object@@UEAA@XZ", "??4__non_rtti_object@@QAEAAV0@ABV0@@Z", "??4__non_rtti_object@@QEAAAEAV0@AEBV0@@Z",
                NULL, NULL, NULL, NULL);
    }
    else if (!strcmp(sec, "typeinfo")) type_info_class();
    else if (!strcmp(sec, "runtime")) run_time();
    else if (!strcmp(sec, "handlers")) handlers();
    else if (!strcmp(sec, "undname")) undname();
    else if (!strcmp(sec, "stdtypeinfo")) std_type_info();
    else if (!strcmp(sec, "mbs")) mbs();
    else if (!strcmp(sec, "strings")) strings();
    else if (!strcmp(sec, "stringtold")) stringtold();
    else if (!strcmp(sec, "locale")) locale_structure();
    else if (!strcmp(sec, "tnames")) tnames();
    else if (!strcmp(sec, "wild")) wild(argv[0]);
    else if (!strcmp(sec, "wildchild")) wild_child(argc > 3 ? argv[3] : "");
    else if (!strcmp(sec, "environment")) environment();
    else if (!strcmp(sec, "ioinfo")) ioinfo();
    else if (!strcmp(sec, "temporary")) temporary();
    else return 2;
    return 0;
}
