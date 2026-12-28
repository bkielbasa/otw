/* cc2263.c (#2263, #2241): COMCTL32's helpers a program finds by ordinal or
 * by name: the memory functions (71 to 74), Str_GetPtr and Str_SetPtr (233
 * to 236), DPA_*, DSA_*, the MRU lists (151 to 157, 167, 169, 400 to 404),
 * SHLWAPI's string functions (350 to 377), DllGetVersion,
 * RegisterClassNameW, ImageList_GetFlags, ImageList_GetDragImage,
 * ImageList_SetDragCursorImage and ordinal 390, and LVM_GETVIEW.
 *
 *     cc2263.exe PART      exports alloc str dpa dsa stream mru shl image misc
 *                          found more
 *
 * One line a case. Every function is found with GetProcAddress, by ordinal
 * where it has no name in one version, and called through `call`, which in a
 * 32-bit build also measures how many stack dwords the function pops
 * (`pops` lines at the end). A call that faults prints "fault". Built with
 * a manifest for version 6 too (ctl2222v6.rc).
 */
#define _CRT_SECURE_NO_WARNINGS
#define COBJMACROS
#include <windows.h>
#include <commctrl.h>
#include <ole2.h>
#include <stdio.h>
#include <stdarg.h>

typedef UINT_PTR U;
static HMODULE cc;
static int fault;
static int pops[1024];

static U raw(FARPROC f, int n, const U *a, int *popped)
{
#ifdef _M_IX86
    DWORD r = 0, start = 0, pushed = 0, after = 0;
    __asm {
        mov start, esp
        mov ecx, n
        mov edx, a
    more:
        test ecx, ecx
        jz ready
        dec ecx
        push dword ptr [edx + ecx * 4]
        jmp more
    ready:
        mov pushed, esp
        call f
        mov after, esp
        mov esp, start
        mov r, eax
    }
    *popped = (int)(after - pushed) / 4;
    return r;
#else
    typedef U (*F)(U, U, U, U, U, U, U, U);
    *popped = -1;
    (void)n;
    return ((F)f)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
#endif
}

/* The function at an ordinal, with n pointer-sized arguments. */
static U call(int ordinal, int n, ...)
{
    U a[8] = {0}, r = 0;
    int i, popped = -1;
    va_list l;
    FARPROC f = GetProcAddress(cc, MAKEINTRESOURCEA(ordinal));
    va_start(l, n);
    for (i = 0; i < n; i++) a[i] = va_arg(l, U);
    va_end(l);
    fault = 0;
    if (!f) { fault = 2; return 0; }
    __try { r = raw(f, n, a, &popped); }
    __except (EXCEPTION_EXECUTE_HANDLER) { fault = 1; }
    if (!fault) pops[ordinal] = popped + 1;
    return r;
}
#define A(x) ((U)(x))

static const char *f_(void) { return fault == 2 ? " missing" : fault ? " fault" : ""; }

/* A result and whether the call faulted, taken before the arguments beside
 * it are worked out (their order is the compiler's). */
static const char *res(U r)
{
    static char text[8][32];
    static int next;
    char *t = text[next++ % 8];
    sprintf(t, "%d%s", (int)r, f_());
    return t;
}

/* GetSize, the last call's fault kept. */
static int size_of(const void *p)
{
    int kept = fault, n = (int)call(74, 1, A(p));
    fault = kept;
    return n;
}

static void print_pops(void)
{
    int i;
    for (i = 0; i < 1024; i++)
        if (pops[i]) printf("pops %d: %d\n", i, pops[i] - 1);
}

/* ---- exports ---------------------------------------------------------- */

static void exports(void)
{
    BYTE *base = (BYTE *)cc;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_EXPORT_DIRECTORY *d = (IMAGE_EXPORT_DIRECTORY *)(base + nt->OptionalHeader.DataDirectory[0].VirtualAddress);
    DWORD *functions = (DWORD *)(base + d->AddressOfFunctions), *names = (DWORD *)(base + d->AddressOfNames);
    WORD *ordinals = (WORD *)(base + d->AddressOfNameOrdinals);
    DWORD i, n;
    for (i = 0; i < d->NumberOfFunctions; i++) {
        const char *name = "-";
        if (!functions[i]) continue;
        for (n = 0; n < d->NumberOfNames; n++)
            if (ordinals[n] == i) name = (const char *)(base + names[n]);
        printf("export %lu %s\n", d->Base + i, name);
    }
}

/* ---- the memory functions --------------------------------------------- */

static int zeroed(const BYTE *p, int from, int to)
{
    for (; from < to; from++) if (p[from]) return 0;
    return 1;
}

static void alloc(void)
{
    BYTE *p, *q;
    U r;
    int sizes[] = {0, 1, 5, 100, 70000}, i;
    for (i = 0; i < 5; i++) {
        p = (BYTE *)call(71, 1, A(sizes[i]));
        printf("Alloc %d: %s%s", sizes[i], p ? "a block" : "NULL", f_());
        if (p) {
            printf(" zeroed %d", zeroed(p, 0, sizes[i]));
            r = call(74, 1, A(p)); printf(" GetSize %d%s", (int)r, f_());
            printf(" LocalSize %d", (int)LocalSize(p));
            printf(" process heap %d", HeapValidate(GetProcessHeap(), 0, p));
            r = call(73, 1, A(p)); printf(" Free %d%s", (int)r, f_());
        }
        printf("\n");
    }
    p = (BYTE *)call(71, 1, A(-1)); printf("Alloc -1: %s%s error %lu\n", p ? "a block" : "NULL", f_(), GetLastError());
    p = (BYTE *)call(72, 2, A(0), A(10)); printf("ReAlloc NULL 10: %s%s", p ? "a block" : "NULL", f_());
    if (p) {
        printf(" zeroed %d size %d\n", zeroed(p, 0, 10), size_of(p));
        memset(p, 7, 10);
        q = (BYTE *)call(72, 2, A(p), A(5000));
        printf("ReAlloc to 5000: %s%s kept %d rest zeroed %d size %d\n", q ? "a block" : "NULL", f_(), q && q[9] == 7, q && zeroed(q, 10, 5000), size_of(q));
        p = (BYTE *)call(72, 2, A(q), A(4));
        printf("ReAlloc to 4: %s%s kept %d size %d\n", p ? "a block" : "NULL", f_(), p && p[3] == 7, size_of(p));
        q = (BYTE *)call(72, 2, A(p), A(0));
        printf("ReAlloc to 0: %s%s", q ? "a block" : "NULL", f_());
        if (q) printf(" size %d", size_of(q));
        printf("\n");
    } else printf("\n");
    p = (BYTE *)call(72, 2, A(0), A(0)); printf("ReAlloc NULL 0: %s%s\n", p ? "a block" : "NULL", f_());
    r = call(73, 1, A(0)); printf("Free NULL: %d%s\n", (int)r, f_());
    r = call(74, 1, A(0)); printf("GetSize NULL: %d%s\n", (int)r, f_());
}

/* ---- Str_GetPtr and Str_SetPtr ---------------------------------------- */

static void str(void)
{
    static const int lengths[] = {0, 1, 3, 6, 7, 20, -1};
    int i, j;
    for (i = 0; i < 7; i++) {
        char a[24];
        WCHAR w[24];
        U r;
        memset(a, '#', 24); a[23] = 0;
        for (j = 0; j < 23; j++) w[j] = '#';
        w[23] = 0;
        r = call(233, 3, A("abcdef"), A(a), A(lengths[i])); printf("Str_GetPtrA abcdef %d: %d%s '%s' then '%s'\n", lengths[i], (int)r, f_(), a, a + strlen(a) + 1 < a + 24 ? a + strlen(a) + 1 : "");
        r = call(235, 3, A(L"abcdef"), A(w), A(lengths[i])); printf("Str_GetPtrW abcdef %d: %d%s '%ls' then '%ls'\n", lengths[i], (int)r, f_(), w, wcslen(w) < 23 ? w + wcslen(w) + 1 : L"");
        r = call(233, 3, A("abcdef"), A(0), A(lengths[i])); printf("Str_GetPtrA abcdef NULL %d: %d%s\n", lengths[i], (int)r, f_());
        r = call(235, 3, A(L"abcdef"), A(0), A(lengths[i])); printf("Str_GetPtrW abcdef NULL %d: %d%s\n", lengths[i], (int)r, f_());
        memset(a, '#', 24); a[23] = 0;
        r = call(233, 3, A(0), A(a), A(lengths[i])); printf("Str_GetPtrA NULL %d: %d%s '%s'\n", lengths[i], (int)r, f_(), a);
        for (j = 0; j < 23; j++) w[j] = '#';
        r = call(235, 3, A(0), A(w), A(lengths[i])); printf("Str_GetPtrW NULL %d: %d%s '%ls'\n", lengths[i], (int)r, f_(), w);
        r = call(233, 3, A(0), A(0), A(lengths[i])); printf("Str_GetPtrA NULL NULL %d: %d%s\n", lengths[i], (int)r, f_());
        r = call(235, 3, A(0), A(0), A(lengths[i])); printf("Str_GetPtrW NULL NULL %d: %d%s\n", lengths[i], (int)r, f_());
    }
    {
        char *p = NULL, *before;
        U r = call(234, 2, A(&p), A("hello"));
        printf("Str_SetPtrA hello: %d%s '%s' GetSize %d LocalSize %d process heap %d\n", (int)r, f_(), p ? p : "(NULL)", size_of(p), (int)LocalSize(p), HeapValidate(GetProcessHeap(), 0, p));
        r = call(234, 2, A(&p), A("a longer text than before")); printf("Str_SetPtrA longer: %d%s '%s' GetSize %d\n", (int)r, f_(), p ? p : "(NULL)", size_of(p));
        before = p;
        r = call(234, 2, A(&p), A("ab")); printf("Str_SetPtrA shorter: %d%s '%s' GetSize %d\n", (int)r, f_(), p ? p : "(NULL)", size_of(p));
        r = call(234, 2, A(&p), A("")); printf("Str_SetPtrA empty: %d%s '%s' GetSize %d\n", (int)r, f_(), p ? p : "(NULL)", size_of(p));
        r = call(234, 2, A(&p), A(0)); printf("Str_SetPtrA NULL: %d%s %s\n", (int)r, f_(), p ? p : "(NULL)");
        r = call(234, 2, A(&p), A(0)); printf("Str_SetPtrA NULL again: %d%s %s\n", (int)r, f_(), p ? p : "(NULL)");
        r = call(234, 2, A(0), A("x")); printf("Str_SetPtrA of no pointer: %d%s\n", (int)r, f_());
        r = call(234, 2, A(0), A(0)); printf("Str_SetPtrA of no pointer NULL: %d%s\n", (int)r, f_());
        (void)before;
    }
    {
        WCHAR *p = NULL;
        U r = call(236, 2, A(&p), A(L"hello"));
        printf("Str_SetPtrW hello: %d%s '%ls' GetSize %d LocalSize %d\n", (int)r, f_(), p ? p : L"(NULL)", size_of(p), (int)LocalSize(p));
        r = call(236, 2, A(&p), A(L"")); printf("Str_SetPtrW empty: %d%s '%ls' GetSize %d\n", (int)r, f_(), p ? p : L"(NULL)", size_of(p));
        r = call(236, 2, A(&p), A(0)); printf("Str_SetPtrW NULL: %d%s %ls\n", (int)r, f_(), p ? p : L"(NULL)");
        r = call(236, 2, A(0), A(L"x")); printf("Str_SetPtrW of no pointer: %d%s\n", (int)r, f_());
        r = call(236, 2, A(0), A(0)); printf("Str_SetPtrW of no pointer NULL: %d%s\n", (int)r, f_());
    }
}

/* ---- DPA --------------------------------------------------------------- */

struct dpa { int count; void **items; };

static void show(struct dpa *d)
{
    int i;
    if (!d) { printf(" (no array)\n"); return; }
    printf(" [");
    for (i = 0; i < d->count; i++) printf("%s%d", i ? " " : "", (int)(INT_PTR)d->items[i]);
    printf("]\n");
}

static int enum_stop;
static int CALLBACK enum_cb(void *p, void *data)
{
    printf(" (%d,%d)", (int)(INT_PTR)p, (int)(INT_PTR)data);
    return (int)(INT_PTR)p != enum_stop;
}

/* An item is KEY * 10 + a number that tells equal ones apart. */
static int compares;
static int CALLBACK compare_cb(void *a, void *b, LPARAM l)
{
    compares++;
    if (l == 99) printf(" (%d?%d)", (int)(INT_PTR)a, (int)(INT_PTR)b);
    return (int)(INT_PTR)a / 10 - (int)(INT_PTR)b / 10;
}

static int merge_null;
static void *CALLBACK merge_cb(UINT msg, void *a, void *b, LPARAM l)
{
    printf(" %u(%d,%d,%d)", msg, (int)(INT_PTR)a, (int)(INT_PTR)b, (int)l);
    if (merge_null == (int)msg) return NULL;
    return msg == 1 ? a : a;
}

static struct dpa *filled(int n, ...)
{
    struct dpa *d = (struct dpa *)call(328, 1, A(4));
    va_list l;
    int i;
    va_start(l, n);
    for (i = 0; i < n; i++) call(334, 3, A(d), A(0x7fffffff), A(va_arg(l, int)));
    va_end(l);
    return d;
}

static void dpa(void)
{
    static const int grows[] = {0, 1, 8, 100, -1};
    static const int wheres[] = {0, 1, 3, 9, -1, -2, 0x7ffffffe, 0x7fffffff};
    struct dpa *d, *e;
    HANDLE heap;
    U r;
    int i, j, k;
    for (i = 0; i < 5; i++) {
        d = (struct dpa *)call(328, 1, A(grows[i]));
        printf("DPA_Create %d: %s%s", grows[i], d ? "an array" : "NULL", f_());
        if (d) {
            printf(" count %d items %s", d->count, d->items ? "a block" : "NULL");
            r = call(334, 3, A(d), A(0), A(11)); printf(" insert %d%s room %d", (int)r, f_(), d->items ? (int)(HeapSize(GetProcessHeap(), 0, d->items) / sizeof(void *)) : 0);
            r = call(329, 1, A(d)); printf(" DPA_Destroy %d%s", (int)r, f_());
        }
        printf("\n");
    }
    heap = HeapCreate(0, 0, 0);
    d = (struct dpa *)call(340, 2, A(4), A(heap));
    printf("DPA_CreateEx its own heap: %s%s", d ? "an array" : "NULL", f_());
    if (d) {
        call(334, 3, A(d), A(0), A(5));
        printf(" array in it %d items in it %d destroy %d", HeapValidate(heap, 0, d), HeapValidate(heap, 0, d->items), (int)call(329, 1, A(d)));
    }
    printf("\n");
    d = (struct dpa *)call(340, 2, A(4), A(0)); printf("DPA_CreateEx NULL heap: %s%s\n", d ? "an array" : "NULL", f_());
    r = call(329, 1, A(0)); printf("DPA_Destroy NULL: %d%s\n", (int)r, f_());

    for (i = 0; i < 8; i++) {
        d = filled(3, 11, 21, 31);
        r = call(334, 3, A(d), A(wheres[i]), A(77)); printf("DPA_InsertPtr %d of 3: %d%s", wheres[i], (int)r, f_()); show(d);
        d = filled(3, 11, 21, 31);
        r = call(335, 3, A(d), A(wheres[i]), A(77)); printf("DPA_SetPtr %d of 3: %d%s", wheres[i], (int)r, f_()); if (d->count < 50) show(d); else printf(" count %d\n", d->count);
        d = filled(3, 11, 21, 31);
        r = call(336, 2, A(d), A(wheres[i])); printf("DPA_DeletePtr %d of 3: %d%s", wheres[i], (int)r, f_()); show(d);
        r = call(332, 2, A(d), A(wheres[i])); printf("DPA_GetPtr %d of 2 or 3: %d%s\n", wheres[i], (int)r, f_());
    }
    d = filled(4, 11, 21, 21, 31);
    printf("DPA_GetPtrIndex 21: %d", (int)call(333, 2, A(d), A(21)));
    printf(" 99: %s\n", res(call(333, 2, A(d), A(99))));
    r = call(330, 2, A(d), A(50)); printf("DPA_Grow 50: %d%s room %d", (int)r, f_(), (int)(HeapSize(GetProcessHeap(), 0, d->items) / sizeof(void *))); show(d);
    r = call(330, 2, A(d), A(1)); printf("DPA_Grow 1: %d%s room %d", (int)r, f_(), (int)(HeapSize(GetProcessHeap(), 0, d->items) / sizeof(void *))); show(d);
    e = (struct dpa *)call(331, 2, A(d), A(0)); printf("DPA_Clone to a new one: %s%s", e ? "an array" : "NULL", f_()); show(e);
    e = filled(6, 1, 2, 3, 4, 5, 6);
    r = call(331, 2, A(d), A(e)); printf("DPA_Clone over six: the same %d%s", r == A(e), f_()); show(e);
    e = (struct dpa *)call(331, 2, A(0), A(0)); printf("DPA_Clone NULL: %s%s\n", e ? "an array" : "NULL", f_());
    r = call(337, 1, A(d)); printf("DPA_DeleteAllPtrs: %d%s items %s", (int)r, f_(), d->items ? "a block" : "NULL"); show(d);
    r = call(334, 3, A(d), A(0), A(5)); printf("insert after it: %d", (int)r); show(d);

    printf("NULL array:");
    printf(" DPA_Grow %s", res(call(330, 2, A(0), A(5))));
    printf(" DPA_GetPtr %s", res(call(332, 2, A(0), A(0))));
    printf(" DPA_GetPtrIndex %s", res(call(333, 2, A(0), A(5))));
    printf(" DPA_InsertPtr %s", res(call(334, 3, A(0), A(0), A(5))));
    printf(" DPA_SetPtr %s", res(call(335, 3, A(0), A(0), A(5))));
    printf(" DPA_DeletePtr %s", res(call(336, 2, A(0), A(0))));
    printf(" DPA_DeleteAllPtrs %s", res(call(337, 1, A(0))));
    r = call(338, 3, A(0), A(compare_cb), A(0)); printf(" DPA_Sort %d%s", (int)r, f_());
    r = call(339, 6, A(0), A(5), A(0), A(compare_cb), A(0), A(0)); printf(" DPA_Search %d%s", (int)r, f_());
    call(385, 3, A(0), A(enum_cb), A(7)); printf(" DPA_EnumCallback%s", f_());
    call(386, 3, A(0), A(enum_cb), A(7)); printf(" DPA_DestroyCallback%s\n", f_());

    d = filled(4, 11, 21, 31, 41);
    enum_stop = 31;
    printf("DPA_EnumCallback stopped at 31:"); call(385, 3, A(d), A(enum_cb), A(7)); printf("%s", f_()); show(d);
    enum_stop = 0;
    printf("DPA_EnumCallback:"); call(385, 3, A(d), A(enum_cb), A(7)); printf("%s\n", f_());
    call(385, 3, A(d), A(0), A(7)); printf("DPA_EnumCallback of no function:%s\n", f_());
    enum_stop = 21;
    printf("DPA_DestroyCallback stopped at 21:"); call(386, 3, A(d), A(enum_cb), A(7)); printf("%s\n", f_());

    d = filled(9, 31, 11, 21, 32, 12, 22, 33, 13, 5);
    compares = 0;
    r = call(338, 3, A(d), A(compare_cb), A(0)); printf("DPA_Sort: %d%s", (int)r, f_()); show(d);
    d = filled(1, 5); r = call(338, 3, A(d), A(compare_cb), A(0)); printf("DPA_Sort of one: %d%s", (int)r, f_()); show(d);
    d = filled(0); r = call(338, 3, A(d), A(compare_cb), A(0)); printf("DPA_Sort of none: %d%s", (int)r, f_()); show(d);

    {
        static const int keys[] = {5, 10, 25, 20, 30, 50, 95};
        static const int options[] = {0, 1, 3, 5, 7, 2, 4};
        d = filled(7, 11, 21, 22, 23, 24, 51, 61);
        for (i = 0; i < 7; i++) for (j = 0; j < 7; j++) for (k = 0; k < 3; k++) {
            r = call(339, 6, A(d), A(keys[i]), A(k == 2 ? -1 : k * 3), A(compare_cb), A(0), A(options[j]));
            printf("DPA_Search key %d from %d options %d: %d%s\n", keys[i], k == 2 ? -1 : k * 3, options[j], (int)r, f_());
        }
        printf("DPA_Search asks:"); call(339, 6, A(d), A(20), A(0), A(compare_cb), A(99), A(0)); printf("\n");
        printf("DPA_Search sorted asks:"); call(339, 6, A(d), A(20), A(0), A(compare_cb), A(99), A(1)); printf("\n");
        r = call(339, 6, A(filled(0)), A(20), A(0), A(compare_cb), A(0), A(0)); printf("DPA_Search of none: %d%s\n", (int)r, f_());
        r = call(339, 6, A(filled(0)), A(20), A(0), A(compare_cb), A(0), A(1)); printf("DPA_Search of none sorted: %d%s\n", (int)r, f_());
        r = call(339, 6, A(filled(0)), A(20), A(0), A(compare_cb), A(0), A(3)); printf("DPA_Search of none before: %d%s\n", (int)r, f_());
        r = call(339, 6, A(filled(0)), A(20), A(0), A(compare_cb), A(0), A(5)); printf("DPA_Search of none after: %d%s\n", (int)r, f_());
    }

    {
        static const int flags[] = {0, 1, 2, 3, 4, 5, 8, 9, 6};
        for (i = 0; i < 9; i++) for (merge_null = 0; merge_null < 4; merge_null++) {
            if (merge_null && i != 1 && i != 5 && i != 7 && i != 3) continue;
            d = filled(4, 31, 11, 21, 71);
            e = filled(4, 52, 22, 12, 82);
            printf("DPA_Merge flags %d null for %d:", flags[i], merge_null);
            r = call(11, 6, A(d), A(e), A(flags[i]), A(compare_cb), A(merge_cb), A(5));
            printf(" -> %d%s", (int)r, f_()); show(d);
            printf("  source"); show(e);
        }
        merge_null = 0;
        for (i = 0; i < 4; i++) {
            static const int f[] = {1, 3, 5, 9};
            d = filled(4, 11, 21, 22, 31); e = filled(3, 23, 24, 41);
            printf("DPA_Merge equal ones flags %d:", f[i]);
            r = call(11, 6, A(d), A(e), A(f[i]), A(compare_cb), A(merge_cb), A(5)); printf(" -> %d%s", (int)r, f_()); show(d);
        }
        d = filled(2, 11, 21); e = filled(0);
        for (i = 0; i < 4; i++) {
            static const int f[] = {1, 3, 5, 9};
            d = filled(2, 11, 21);
            printf("DPA_Merge nothing in flags %d:", f[i]); r = call(11, 6, A(d), A(e), A(f[i]), A(compare_cb), A(merge_cb), A(5)); printf(" -> %d%s", (int)r, f_()); show(d);
            d = filled(0);
            printf("DPA_Merge into nothing flags %d:", f[i]); r = call(11, 6, A(d), A(filled(2, 11, 21)), A(f[i]), A(compare_cb), A(merge_cb), A(5)); printf(" -> %d%s", (int)r, f_()); show(d);
        }
        d = filled(2, 11, 21);
        r = call(11, 6, A(0), A(d), A(1), A(compare_cb), A(merge_cb), A(5)); printf("DPA_Merge to NULL: %d%s\n", (int)r, f_());
        r = call(11, 6, A(d), A(0), A(1), A(compare_cb), A(merge_cb), A(5)); printf("DPA_Merge from NULL: %d%s\n", (int)r, f_());
        r = call(11, 6, A(d), A(d), A(1), A(0), A(merge_cb), A(5)); printf("DPA_Merge no compare: %d%s\n", (int)r, f_());
        r = call(11, 6, A(d), A(d), A(1), A(compare_cb), A(0), A(5)); printf("DPA_Merge no merge: %d%s\n", (int)r, f_());
    }
    {
        typedef ULONGLONG (WINAPI *SIZE)(void *);
        SIZE size = (SIZE)GetProcAddress(cc, "DPA_GetSize");
        printf("DPA_GetSize by name: %s\n", size ? "found" : "not found");
        if (size) {
            d = filled(3, 1, 2, 3); printf("DPA_GetSize of 3: %d", (int)size(d));
            call(330, 2, A(d), A(50)); printf(" grown to 50: %d", (int)size(d));
            d = filled(0); printf(" of none: %d NULL: %d; pointer size %d\n", (int)size(d), (int)size(0), (int)sizeof(void *));
        }
    }
}

/* ---- DPA_LoadStream, DPA_SaveStream ----------------------------------- */

struct info { int pos; void *item; };
static int stream_stop;
static HRESULT save_hr, load_hr;

static HRESULT CALLBACK save_cb(struct info *i, IStream *s, void *data)
{
    int v = (int)(INT_PTR)i->item;
    printf(" (%d,%d,%d)", i->pos, v, (int)(INT_PTR)data);
    if (v == stream_stop) return save_hr;
    IStream_Write(s, &v, 4, NULL);
    return S_OK;
}

static HRESULT CALLBACK load_cb(struct info *i, IStream *s, void *data)
{
    int v = 0;
    IStream_Read(s, &v, 4, NULL);
    printf(" (%d,%s,%d)", i->pos, i->item ? "item" : "0", (int)(INT_PTR)data);
    if (v == stream_stop) return load_hr;
    i->item = (void *)(INT_PTR)v;
    return S_OK;
}

static void bytes_of(IStream *s)
{
    LARGE_INTEGER zero = {0};
    ULARGE_INTEGER at;
    BYTE b[200];
    ULONG n = 0, i;
    IStream_Seek(s, zero, STREAM_SEEK_CUR, &at);
    printf("  at %d bytes", (int)at.QuadPart);
    IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
    IStream_Read(s, b, sizeof b, &n);
    for (i = 0; i < n; i++) printf(" %02x", b[i]);
    printf("\n");
}

static IStream *stream_of(const void *data, int n)
{
    IStream *s = NULL;
    LARGE_INTEGER zero = {0};
    CreateStreamOnHGlobal(NULL, TRUE, &s);
    if (n) IStream_Write(s, data, n, NULL);
    IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
    return s;
}

static void stream(void)
{
    static const HRESULT codes[] = {S_OK, S_FALSE, E_FAIL, 2};
    LARGE_INTEGER zero = {0};
    ULARGE_INTEGER at;
    struct dpa *d, *e;
    IStream *s;
    HRESULT r;
    int i, n;
    for (i = 0; i < 4; i++) {
        stream_stop = 21; save_hr = codes[i];
        d = filled(3, 11, 21, 31);
        s = stream_of("", 0);
        printf("DPA_SaveStream with %08lx at the second:", codes[i]);
        r = (HRESULT)call(10, 4, A(d), A(save_cb), A(s), A(6)); printf(" -> %08lx%s\n", r, f_());
        bytes_of(s);
    }
    stream_stop = 0;
    s = stream_of("", 0);
    printf("DPA_SaveStream of none:"); r = (HRESULT)call(10, 4, A(filled(0)), A(save_cb), A(s), A(6)); printf(" -> %08lx%s\n", r, f_()); bytes_of(s);
    s = stream_of("prefix", 6);
    IStream_Seek(s, zero, STREAM_SEEK_END, NULL);
    printf("DPA_SaveStream after six bytes:"); r = (HRESULT)call(10, 4, A(filled(3, 11, 21, 31)), A(save_cb), A(s), A(6)); printf(" -> %08lx%s\n", r, f_()); bytes_of(s);

    for (i = 0; i < 4; i++) {
        stream_stop = 0;
        s = stream_of("", 0);
        d = filled(3, 11, 21, 31);
        printf("saved:"); call(10, 4, A(d), A(save_cb), A(s), A(6)); printf("\n");
        IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
        stream_stop = 21; load_hr = codes[i]; e = (struct dpa *)1;
        printf("DPA_LoadStream with %08lx at the second:", codes[i]);
        r = (HRESULT)call(9, 4, A(&e), A(load_cb), A(s), A(6)); printf(" -> %08lx%s", r, f_());
        IStream_Seek(s, zero, STREAM_SEEK_CUR, &at); printf(" at %d", (int)at.QuadPart);
        if (e == (struct dpa *)1) printf(" untouched\n"); else show(e);
    }
    stream_stop = 0;
    for (n = 0; n < 7; n++) {
        /* A header (size, version, count) as saved, changed in one place. */
        DWORD h[6] = {0};
        int len = 24;
        h[0] = 24; h[1] = 1; h[2] = 3; h[3] = 11; h[4] = 21; h[5] = 31;
        if (n == 1) h[0] = 12;
        if (n == 2) h[1] = 2;
        if (n == 3) h[2] = 0, h[0] = 12, len = 12;
        if (n == 4) len = 8;
        if (n == 5) len = 0;
        if (n == 6) h[0] = 100;
        s = stream_of(h, len); e = (struct dpa *)1;
        printf("DPA_LoadStream header %lu %lu %lu, %d bytes:", h[0], h[1], h[2], len);
        r = (HRESULT)call(9, 4, A(&e), A(load_cb), A(s), A(6)); printf(" -> %08lx%s", r, f_());
        IStream_Seek(s, zero, STREAM_SEEK_CUR, &at); printf(" at %d", (int)at.QuadPart);
        if (e == (struct dpa *)1) printf(" untouched\n"); else show(e);
    }
    s = stream_of("", 0);
    r = (HRESULT)call(9, 4, A(0), A(load_cb), A(s), A(6)); printf("DPA_LoadStream to NULL: %08lx%s\n", r, f_());
    e = (struct dpa *)1;
    r = (HRESULT)call(9, 4, A(&e), A(0), A(s), A(6)); printf("DPA_LoadStream no function: %08lx%s %s\n", r, f_(), e == (struct dpa *)1 ? "untouched" : e ? "set" : "NULL");
    e = (struct dpa *)1;
    r = (HRESULT)call(9, 4, A(&e), A(load_cb), A(0), A(6)); printf("DPA_LoadStream no stream: %08lx%s %s\n", r, f_(), e == (struct dpa *)1 ? "untouched" : e ? "set" : "NULL");
    r = (HRESULT)call(10, 4, A(0), A(save_cb), A(s), A(6)); printf("DPA_SaveStream of NULL: %08lx%s\n", r, f_());
    r = (HRESULT)call(10, 4, A(d), A(0), A(s), A(6)); printf("DPA_SaveStream no function: %08lx%s\n", r, f_());
    r = (HRESULT)call(10, 4, A(d), A(save_cb), A(0), A(6)); printf("DPA_SaveStream no stream: %08lx%s\n", r, f_());
}

/* ---- DSA --------------------------------------------------------------- */

struct dsa { int count; BYTE *items; };

static void show_dsa(struct dsa *d)
{
    int i;
    printf(" [");
    for (i = 0; i < d->count; i++) { int *p = (int *)call(323, 2, A(d), A(i)); printf("%s%d", i ? " " : "", p ? *p : -7777); }
    printf("]\n");
}

static int CALLBACK dsa_cb(void *p, void *data)
{
    printf(" (%d,%d)", *(int *)p, (int)(INT_PTR)data);
    return *(int *)p != enum_stop;
}

static struct dsa *structs(int n, ...)
{
    struct dsa *d = (struct dsa *)call(320, 2, A(4), A(2));
    va_list l;
    int i, v;
    va_start(l, n);
    for (i = 0; i < n; i++) { v = va_arg(l, int); call(324, 3, A(d), A(0x7fffffff), A(&v)); }
    va_end(l);
    return d;
}

static void dsa(void)
{
    static const int wheres[] = {0, 1, 3, 9, -1, 0x7ffffffe, 0x7fffffff};
    static const int makes[][2] = {{4, 2}, {0, 2}, {4, 0}, {-1, 2}, {4, -1}, {3, 2}};
    struct dsa *d;
    int i, v;
    U r;
    for (i = 0; i < 6; i++) {
        d = (struct dsa *)call(320, 2, A(makes[i][0]), A(makes[i][1]));
        printf("DSA_Create %d %d: %s%s", makes[i][0], makes[i][1], d ? "an array" : "NULL", f_());
        if (d) {
            v = 0x01020304;
            printf(" count %d", d->count);
            r = call(324, 3, A(d), A(0), A(&v)); printf(" insert %d%s", (int)r, f_());
            r = call(324, 3, A(d), A(1), A(&v)); printf(" and %d%s", (int)r, f_());
            if (d->count == 2) printf(" apart %d", (int)((BYTE *)call(323, 2, A(d), A(1)) - (BYTE *)call(323, 2, A(d), A(0))));
            printf(" second field the items %d", (void *)d->items == (void *)call(323, 2, A(d), A(0)));
            r = call(321, 1, A(d)); printf(" DSA_Destroy %d%s", (int)r, f_());
        }
        printf("\n");
    }
    r = call(321, 1, A(0)); printf("DSA_Destroy NULL: %d%s\n", (int)r, f_());
    for (i = 0; i < 7; i++) {
        d = structs(3, 1, 2, 3); v = 77;
        r = call(324, 3, A(d), A(wheres[i]), A(&v)); printf("DSA_InsertItem %d of 3: %d%s", wheres[i], (int)r, f_()); show_dsa(d);
        d = structs(3, 1, 2, 3);
        r = call(325, 3, A(d), A(wheres[i]), A(&v)); printf("DSA_SetItem %d of 3: %d%s", wheres[i], (int)r, f_()); if (d->count < 50) show_dsa(d); else printf(" count %d\n", d->count);
        d = structs(3, 1, 2, 3); v = 55;
        r = call(322, 3, A(d), A(wheres[i]), A(&v)); printf("DSA_GetItem %d of 3: %d%s gives %d\n", wheres[i], (int)r, f_(), v);
        r = call(323, 2, A(d), A(wheres[i])); printf("DSA_GetItemPtr %d of 3: %s%s\n", wheres[i], r ? "a pointer" : "NULL", f_());
        r = call(326, 2, A(d), A(wheres[i])); printf("DSA_DeleteItem %d of 3: %d%s", wheres[i], (int)r, f_()); show_dsa(d);
    }
    d = structs(3, 1, 2, 3);
    r = call(327, 1, A(d)); printf("DSA_DeleteAllItems: %d%s", (int)r, f_()); show_dsa(d);
    v = 5; r = call(324, 3, A(d), A(0), A(&v)); printf("insert after it: %d", (int)r); show_dsa(d);
    d = structs(3, 1, 2, 3); enum_stop = 2;
    printf("DSA_EnumCallback stopped at 2:"); call(387, 3, A(d), A(dsa_cb), A(7)); printf("%s", f_()); show_dsa(d);
    printf("DSA_DestroyCallback stopped at 2:"); call(388, 3, A(d), A(dsa_cb), A(7)); printf("%s\n", f_());
    printf("NULL array:");
    v = 55;
    printf(" DSA_GetItem %s", res(call(322, 3, A(0), A(0), A(&v)))); printf(" gives %d", v);
    printf(" DSA_GetItemPtr %s", res(call(323, 2, A(0), A(0))));
    printf(" DSA_InsertItem %s", res(call(324, 3, A(0), A(0), A(&v))));
    printf(" DSA_SetItem %s", res(call(325, 3, A(0), A(0), A(&v))));
    printf(" DSA_DeleteItem %s", res(call(326, 2, A(0), A(0))));
    printf(" DSA_DeleteAllItems %s", res(call(327, 1, A(0))));
    call(387, 3, A(0), A(dsa_cb), A(7)); printf(" DSA_EnumCallback%s", f_());
    call(388, 3, A(0), A(dsa_cb), A(7)); printf(" DSA_DestroyCallback%s\n", f_());
    d = structs(3, 1, 2, 3);
    r = call(324, 3, A(d), A(0), A(0)); printf("DSA_InsertItem of no item: %d%s\n", (int)r, f_());
    {
        typedef ULONGLONG (WINAPI *SIZE)(void *);
        typedef void *(WINAPI *CLONE)(void *);
        typedef BOOL (WINAPI *SORT)(void *, void *, LPARAM);
        SIZE size = (SIZE)GetProcAddress(cc, "DSA_GetSize");
        CLONE clone = (CLONE)GetProcAddress(cc, "DSA_Clone");
        SORT sort = (SORT)GetProcAddress(cc, "DSA_Sort");
        printf("by name: DSA_GetSize %s DSA_Clone %s DSA_Sort %s\n", size ? "found" : "not found", clone ? "found" : "not found", sort ? "found" : "not found");
        d = structs(3, 1, 2, 3);
        if (size) printf("DSA_GetSize of 3 of 4 bytes: %d of none %d NULL %d; pointer size %d\n", (int)size(d), (int)size(structs(0)), (int)size(0), (int)sizeof(void *));
        if (clone) { printf("DSA_Clone:"); show_dsa((struct dsa *)clone(d)); printf("DSA_Clone NULL: %s\n", clone(0) ? "an array" : "NULL"); }
    }
}

/* ---- the MRU lists ----------------------------------------------------- */

struct mruinfo { DWORD size; UINT max; UINT flags; HKEY key; const void *subkey; void *compare; };

static void show_key(void)
{
    HKEY k;
    DWORD i, j;
    if (RegOpenKeyExA(HKEY_CURRENT_USER, "Software\\r63\\list", 0, KEY_READ, &k)) { printf("  no key\n"); return; }
    printf("  key:");
    for (i = 0;; i++) {
        WCHAR name[64], data[200];
        DWORD n = 64, size = sizeof data - 2, type;
        memset(data, 0, sizeof data);
        if (RegEnumValueW(k, i, name, &n, NULL, &type, (BYTE *)data, &size)) break;
        printf(" %ls=", name);
        if (type == REG_SZ) printf("'%ls'(%lu)", data, size);
        else { printf("type%lu:", type); for (j = 0; j < size; j++) printf("%02x", ((BYTE *)data)[j]); }
    }
    printf("\n");
    RegCloseKey(k);
}

static int CALLBACK mru_cmpw(const WCHAR *a, const WCHAR *b) { printf(" {%ls?%ls}", a, b); return lstrcmpW(a, b); }
static int CALLBACK mru_cmpb(const void *a, const void *b, DWORD n) { printf(" {%lu}", n); return memcmp(a, b, n); }

static void enum_w(U h)
{
    int i, n = (int)call(403, 4, A(h), A(-1), A(0), A(0));
    printf("  items %d%s:", n, f_());
    for (i = 0; i < n; i++) { WCHAR w[40] = L"?"; int r = (int)call(403, 4, A(h), A(i), A(w), A(40)); printf(" %d'%ls'", r, w); }
    printf("\n");
}

static void mru(void)
{
    static const WCHAR *const adds[] = {L"one", L"two", L"three", L"ONE", L"four", L"two", L""};
    struct mruinfo mi = {sizeof mi, 3, 0, HKEY_CURRENT_USER, L"Software\\r63\\list", NULL};
    U h, r;
    int i, slot;
    printf("MRUINFO %d bytes\n", (int)sizeof mi);
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
    h = call(400, 1, A(&mi)); printf("CreateMRUListW: %s%s\n", h ? "a list" : "NULL", f_()); show_key();
    for (i = 0; i < 7; i++) { r = call(401, 2, A(h), A(adds[i])); printf("AddMRUStringW '%ls': %d%s\n", adds[i], (int)r, f_()); show_key(); enum_w(h); }
    slot = 77; r = call(402, 3, A(h), A(L"FOUR"), A(&slot)); printf("FindMRUStringW FOUR: %d slot %d%s\n", (int)r, slot, f_());
    slot = 77; r = call(402, 3, A(h), A(L"none"), A(&slot)); printf("FindMRUStringW none: %d slot %d%s\n", (int)r, slot, f_());
    r = call(402, 3, A(h), A(L"two"), A(0)); printf("FindMRUStringW no slot: %d%s\n", (int)r, f_());
    {
        WCHAR w[40]; char a[40];
        lstrcpyW(w, L"#########"); r = call(403, 4, A(h), A(1), A(w), A(3)); printf("EnumMRUListW 1 in 3: %d%s '%ls'\n", (int)r, f_(), w);
        lstrcpyW(w, L"#########"); r = call(403, 4, A(h), A(9), A(w), A(40)); printf("EnumMRUListW 9: %d%s '%ls'\n", (int)r, f_(), w);
        lstrcpyW(w, L"#########"); r = call(403, 4, A(h), A(-2), A(w), A(40)); printf("EnumMRUListW -2: %d%s '%ls'\n", (int)r, f_(), w);
        r = call(403, 4, A(h), A(1), A(0), A(0)); printf("EnumMRUListW 1 to NULL: %d%s\n", (int)r, f_());
        lstrcpyA(a, "#########"); r = call(154, 4, A(h), A(1), A(a), A(40)); printf("EnumMRUListA of a W list: %d%s '%s'\n", (int)r, f_(), a);
        lstrcpyA(a, "#########"); r = call(154, 4, A(h), A(1), A(a), A(3)); printf("EnumMRUListA 1 in 3: %d%s '%s'\n", (int)r, f_(), a);
    }
    r = call(401, 2, A(h), A(0)); printf("AddMRUStringW NULL: %d%s\n", (int)r, f_());
    r = call(156, 2, A(h), A(1)); printf("DelMRUString 1: %d%s\n", (int)r, f_()); show_key(); enum_w(h);
    r = call(156, 2, A(h), A(9)); printf("DelMRUString 9: %d%s\n", (int)r, f_());
    r = call(401, 2, A(h), A(L"after")); printf("AddMRUStringW after: %d\n", (int)r); show_key(); enum_w(h);
    r = call(152, 1, A(h)); printf("FreeMRUList: %d%s\n", (int)r, f_()); show_key();
    h = call(400, 1, A(&mi)); printf("again, "); enum_w(h);
    r = call(152, 1, A(h));
    mi.max = 2; h = call(400, 1, A(&mi)); printf("again with room for 2, "); enum_w(h); call(152, 1, A(h)); show_key();
    mi.max = 3;
    r = call(152, 1, A(0)); printf("FreeMRUList NULL: %d%s\n", (int)r, f_());
    r = call(401, 2, A(0), A(L"x")); printf("AddMRUStringW no list: %d%s\n", (int)r, f_());
    r = call(403, 4, A(0), A(-1), A(0), A(0)); printf("EnumMRUListW no list: %d%s\n", (int)r, f_());
    r = call(156, 2, A(0), A(0)); printf("DelMRUString no list: %d%s\n", (int)r, f_());
    mi.size = 4; r = call(400, 1, A(&mi)); printf("CreateMRUListW size 4: %s%s\n", r ? "a list" : "NULL", f_());
    mi.size = 0; r = call(400, 1, A(&mi)); printf("CreateMRUListW size 0: %s%s\n", r ? "a list" : "NULL", f_());
    mi.size = sizeof mi + 8; r = call(400, 1, A(&mi)); printf("CreateMRUListW size too big: %s%s\n", r ? "a list" : "NULL", f_());
    mi.size = sizeof mi; mi.key = 0; r = call(400, 1, A(&mi)); printf("CreateMRUListW no key: %s%s\n", r ? "a list" : "NULL", f_());
    mi.key = HKEY_CURRENT_USER; mi.subkey = 0; r = call(400, 1, A(&mi)); printf("CreateMRUListW no subkey: %s%s\n", r ? "a list" : "NULL", f_());
    mi.subkey = L"Software\\r63\\list"; mi.max = 0; r = call(400, 1, A(&mi)); printf("CreateMRUListW room 0: %s%s\n", r ? "a list" : "NULL", f_());
    r = call(400, 1, A(0)); printf("CreateMRUListW NULL: %s%s\n", r ? "a list" : "NULL", f_());

    /* A compare function of the program's, MRU_CACHEWRITE. */
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
    mi.max = 30; mi.compare = mru_cmpw; mi.flags = 2;
    h = call(400, 1, A(&mi)); printf("with a compare function, flags 2:\n");
    for (i = 0; i < 4; i++) { printf("AddMRUStringW '%ls':", adds[i]); r = call(401, 2, A(h), A(adds[i])); printf(" %d%s\n", (int)r, f_()); show_key(); }
    printf("FindMRUStringW two:"); r = call(402, 3, A(h), A(L"two"), A(0)); printf(" %d\n", (int)r);
    r = call(152, 1, A(h)); printf("FreeMRUList\n"); show_key();
    mi.compare = NULL; mi.flags = 0; mi.max = 30; h = call(400, 1, A(&mi));
    for (i = 0; i < 28; i++) { WCHAR w[8]; wsprintfW(w, L"n%d", i); r = call(401, 2, A(h), A(w)); }
    printf("28 more, room 30: last %d\n", (int)r); show_key(); call(152, 1, A(h));

    /* MRU_BINARY. */
    for (i = 1; i < 4; i += 2) {
        RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
        mi.max = 3; mi.flags = i; mi.compare = i == 1 ? mru_cmpb : NULL;
        h = call(400, 1, A(&mi)); printf("binary, flags %d: %s%s\n", i, h ? "a list" : "NULL", f_());
        printf("AddMRUData 1 2 3:"); r = call(167, 3, A(h), A("\1\2\3"), A(3)); printf(" %d%s\n", (int)r, f_()); show_key();
        printf("AddMRUData 4 5:"); r = call(167, 3, A(h), A("\4\5"), A(2)); printf(" %d%s\n", (int)r, f_()); show_key();
        printf("AddMRUData 1 2 3 again:"); r = call(167, 3, A(h), A("\1\2\3"), A(3)); printf(" %d%s\n", (int)r, f_()); show_key();
        slot = 77; printf("FindMRUData 4 5:"); r = call(169, 4, A(h), A("\4\5"), A(2), A(&slot)); printf(" %d slot %d%s\n", (int)r, slot, f_());
        slot = 77; printf("FindMRUData 4 6:"); r = call(169, 4, A(h), A("\4\6"), A(2), A(&slot)); printf(" %d slot %d%s\n", (int)r, slot, f_());
        { BYTE b[8] = {9, 9, 9, 9}; r = call(403, 4, A(h), A(0), A(b), A(8)); printf("EnumMRUListW 0: %d%s %d %d %d %d\n", (int)r, f_(), b[0], b[1], b[2], b[3]);
          memset(b, 9, 8); r = call(403, 4, A(h), A(0), A(b), A(2)); printf("EnumMRUListW 0 in 2: %d%s %d %d %d\n", (int)r, f_(), b[0], b[1], b[2]); }
        call(152, 1, A(h)); show_key();
    }

    /* The A list and the lazy ones. */
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
    mi.max = 3; mi.flags = 0; mi.compare = NULL; mi.subkey = "Software\\r63\\list";
    h = call(151, 1, A(&mi)); printf("CreateMRUListA: %s%s\n", h ? "a list" : "NULL", f_());
    for (i = 0; i < 2; i++) { r = call(153, 2, A(h), A(i ? "beta\xe9" : "alpha")); printf("AddMRUStringA: %d%s\n", (int)r, f_()); }
    show_key(); enum_w(h);
    slot = 77; r = call(155, 3, A(h), A("ALPHA"), A(&slot)); printf("FindMRUStringA ALPHA: %d slot %d%s\n", (int)r, slot, f_());
    call(152, 1, A(h));
    slot = 77; h = call(157, 4, A(&mi), A("alpha"), A(6), A(&slot)); printf("CreateMRUListLazyA alpha: %s%s slot %d\n", h ? "a list" : "NULL", f_(), slot);
    if (h) { r = call(153, 2, A(h), A("gamma")); printf("AddMRUStringA gamma: %d%s\n", (int)r, f_()); show_key(); call(152, 1, A(h)); show_key(); }
    mi.subkey = L"Software\\r63\\list";
    slot = 77; h = call(404, 4, A(&mi), A(L"gamma"), A(12), A(&slot)); printf("CreateMRUListLazyW gamma: %s%s slot %d\n", h ? "a list" : "NULL", f_(), slot);
    if (h) { enum_w(h); r = call(401, 2, A(h), A(L"delta")); printf("AddMRUStringW delta: %d%s\n", (int)r, f_()); call(152, 1, A(h)); show_key(); }
    slot = 77; h = call(404, 4, A(&mi), A(L"none"), A(10), A(&slot)); printf("CreateMRUListLazyW none: %s%s slot %d\n", h ? "a list" : "NULL", f_(), slot);
    if (h) { call(152, 1, A(h)); show_key(); }
    slot = 77; h = call(404, 4, A(&mi), A(0), A(0), A(&slot)); printf("CreateMRUListLazyW no data: %s%s slot %d\n", h ? "a list" : "NULL", f_(), slot);
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
}

/* ---- SHLWAPI's string functions ---------------------------------------- */

/* Kinds: c (text, character), n (a, b, count), s (text, set or text),
   r (text, end or NULL, character or text), i (text), e (case, a, b, count) */
static const struct { int ordinal; char kind, wide; const char *name; } shl_list[] = {
    {350, 'c', 0, "StrChrA"}, {351, 'r', 0, "StrRChrA"}, {352, 'n', 0, "StrCmpNA"}, {353, 'n', 0, "StrCmpNIA"},
    {354, 's', 0, "StrStrA"}, {355, 's', 0, "StrStrIA"}, {356, 's', 0, "StrCSpnA"}, {357, 'i', 0, "StrToIntA"},
    {358, 'c', 1, "StrChrW"}, {359, 'r', 1, "StrRChrW"}, {360, 'n', 1, "StrCmpNW"}, {361, 'n', 1, "StrCmpNIW"},
    {362, 's', 1, "StrStrW"}, {363, 's', 1, "StrStrIW"}, {364, 's', 1, "StrCSpnW"}, {365, 'i', 1, "StrToIntW"},
    {366, 'c', 0, "StrChrIA"}, {367, 'c', 1, "StrChrIW"}, {368, 'r', 0, "StrRChrIA"}, {369, 'r', 1, "StrRChrIW"},
    {372, 't', 0, "StrRStrIA"}, {373, 't', 1, "StrRStrIW"}, {374, 's', 0, "StrCSpnIA"}, {375, 's', 1, "StrCSpnIW"},
    {376, 'e', 0, "IntlStrEqWorkerA"}, {377, 'e', 1, "IntlStrEqWorkerW"},
};

static void shl(void)
{
    static const char *const at[] = {"abcABCabc", "", "  -42x", "0x1F", "Hello World", "aBc"};
    static const WCHAR *const wt[] = {L"abcABCabc", L"", L"  -42x", L"0x1F", L"Hello World", L"aBc"};
    static const char *const as[] = {"bC", "WORLD", "", "c"};
    static const WCHAR *const ws[] = {L"bC", L"WORLD", L"", L"c"};
    HMODULE sh = LoadLibraryA("shlwapi.dll");
    int f, i, j, k;
    for (f = 0; f < (int)(sizeof shl_list / sizeof *shl_list); f++) {
        FARPROC other = GetProcAddress(sh, shl_list[f].name);
        FARPROC own = GetProcAddress(cc, MAKEINTRESOURCEA(shl_list[f].ordinal));
        int cases = 0, same = 0, wide = shl_list[f].wide, o = shl_list[f].ordinal, pop, bad;
        printf("shl %d %s:", o, shl_list[f].name);
        if (!own) { printf(" no such ordinal\n"); continue; }
        if (!other) { printf(" not in shlwapi\n"); continue; }
        for (i = 0; i < 6; i++) for (j = 0; j < 4; j++) for (k = 0; k < 4; k++) {
            U a[8] = {0}, text = wide ? A(wt[i]) : A(at[i]), second = wide ? A(ws[j]) : A(as[j]), x = 0, y = 0;
            U one = wide ? A(ws[j][0]) : A((BYTE)as[j][0]);
            U end = k ? text + (wide ? 2 : 1) * (U)(strlen(at[i]) / 2) : 0;
            int n = 2;
            switch (shl_list[f].kind) {
            case 'c': a[0] = text; a[1] = one; break;
            case 's': a[0] = text; a[1] = second; break;
            case 'n': a[0] = text; a[1] = second; a[2] = k; n = 3; break;
            case 'r': a[0] = text; a[1] = end; a[2] = one; n = 3; break;
            case 't': a[0] = text; a[1] = end; a[2] = second; n = 3; break;
            case 'i': a[0] = text; n = 1; break;
            case 'e': a[0] = k & 1; a[1] = text; a[2] = second; a[3] = 1 + k / 2; n = 4; break;
            }
            bad = 0;
            __try { y = raw(other, n, a, &pop); } __except (EXCEPTION_EXECUTE_HANDLER) { bad = 1; }
            switch (n) {
            case 1: x = call(o, 1, a[0]); break;
            case 2: x = call(o, 2, a[0], a[1]); break;
            case 3: x = call(o, 3, a[0], a[1], a[2]); break;
            default: x = call(o, 4, a[0], a[1], a[2], a[3]); break;
            }
            cases++;
            if ((int)x == (int)y && bad == fault) same++;
            else if (cases - same < 6) printf(" [%s|%s|%d: %d%s not %d%s]", at[i], as[j], k, (int)x, f_(), (int)y, bad ? " fault" : "");
        }
        printf(" %d of %d as SHLWAPI's\n", same, cases);
    }
}

/* ---- image lists ------------------------------------------------------- */

static void drag(const char *when)
{
    typedef HIMAGELIST (WINAPI *GET)(POINT *, POINT *);
    GET get = (GET)GetProcAddress(cc, "ImageList_GetDragImage");
    POINT p = {-77, -77}, h = {-77, -77};
    HIMAGELIST l;
    int cx = 0, cy = 0;
    if (!get) { printf("ImageList_GetDragImage: not found\n"); return; }
    l = get(&p, &h);
    printf("ImageList_GetDragImage %s: %s", when, l ? "a list" : "NULL");
    if (l) { ImageList_GetIconSize(l, &cx, &cy); printf(" images %d of %dx%d", ImageList_GetImageCount(l), cx, cy); }
    printf(" at %ld,%ld hot spot %ld,%ld\n", p.x, p.y, h.x, h.y);
}

static HIMAGELIST icons(int cx, int cy, UINT flags, int n)
{
    HIMAGELIST l = ImageList_Create(cx, cy, flags, n, 1);
    HDC dc = GetDC(0), m = CreateCompatibleDC(dc);
    int i;
    for (i = 0; i < n; i++) {
        HBITMAP b = CreateCompatibleBitmap(dc, cx, cy), mask = CreateBitmap(cx, cy, 1, 1, NULL);
        HGDIOBJ old = SelectObject(m, b);
        RECT r = {0, 0, cx, cy};
        HBRUSH br = CreateSolidBrush(RGB(200, 40 * i, 10));
        FillRect(m, &r, br); DeleteObject(br);
        SelectObject(m, mask); PatBlt(m, 0, 0, cx, cy, BLACKNESS); SelectObject(m, old);
        ImageList_Add(l, b, flags & ILC_MASK ? mask : NULL);
        DeleteObject(b); DeleteObject(mask);
    }
    DeleteDC(m); ReleaseDC(0, dc);
    return l;
}

static void image(void)
{
    static const UINT flags[] = {0, 1, 4, 5, 8, 9, 0x10, 0x18, 0x19, 0x20, 0x21, 0xFE, 0xFF, 0x2001, 0x8021, 0x10021, 0x20021, 0x40001};
    typedef DWORD (WINAPI *FLAGS)(HIMAGELIST);
    typedef BOOL (WINAPI *CURSOR)(HIMAGELIST, int, int, int);
    FLAGS get = (FLAGS)GetProcAddress(cc, "ImageList_GetFlags");
    CURSOR cursor = (CURSOR)GetProcAddress(cc, "ImageList_SetDragCursorImage");
    HIMAGELIST a = icons(32, 24, ILC_COLOR24 | ILC_MASK, 3), c = icons(16, 16, ILC_COLOR24 | ILC_MASK, 2);
    HIMAGELIST big = icons(64, 64, ILC_COLOR24 | ILC_MASK, 1);
    POINT p, h;
    HWND w = CreateWindowA("Static", "", WS_POPUP | WS_VISIBLE, 0, 0, 200, 200, 0, 0, 0, 0);
    int i;
    BOOL r;
    for (i = 0; i < (int)(sizeof flags / sizeof *flags); i++) {
        HIMAGELIST l = ImageList_Create(16, 16, flags[i], 1, 1);
        printf("ImageList_GetFlags created %x: %s", flags[i], l ? "" : "no list");
        if (get && l) printf("%lx", get(l));
        printf("\n");
        ImageList_Destroy(l);
    }
    if (get) {
        __try { printf("ImageList_GetFlags NULL: %lx\n", get(0)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("ImageList_GetFlags NULL: fault\n"); }
        __try { printf("ImageList_GetFlags not a list: %lx\n", get((HIMAGELIST)&p)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("ImageList_GetFlags not a list: fault\n"); }
    }
    printf("GetFlags %s SetDragCursorImage %s\n", get ? "found" : "not found", cursor ? "found" : "not found");
    drag("before a drag");
    r = cursor ? cursor(c, 0, 1, 2) : -1; printf("ImageList_SetDragCursorImage before a drag: %d\n", r); drag("after it");
    r = ImageList_BeginDrag(a, 1, 5, 6); printf("ImageList_BeginDrag: %d\n", r); drag("in the drag");
    r = ImageList_BeginDrag(a, 1, 5, 6); printf("ImageList_BeginDrag again: %d\n", r);
    r = ImageList_DragEnter(w, 40, 50); printf("ImageList_DragEnter 40,50: %d\n", r); drag("entered");
    r = ImageList_DragMove(60, 70); printf("ImageList_DragMove 60,70: %d\n", r); drag("moved");
    r = cursor ? cursor(c, 1, 0, 0) : -1; printf("ImageList_SetDragCursorImage 0,0: %d\n", r); drag("with it");
    r = cursor ? cursor(c, 1, 3, 4) : -1; printf("ImageList_SetDragCursorImage 3,4: %d\n", r); drag("with it");
    r = cursor ? cursor(c, 1, -10, -7) : -1; printf("ImageList_SetDragCursorImage -10,-7: %d\n", r); drag("with it");
    r = cursor ? cursor(c, 1, 30, 20) : -1; printf("ImageList_SetDragCursorImage 30,20: %d\n", r); drag("with it");
    r = cursor ? cursor(big, 0, 0, 0) : -1; printf("ImageList_SetDragCursorImage of 64x64: %d\n", r); drag("with it");
    r = cursor ? cursor(c, 9, 0, 0) : -1; printf("ImageList_SetDragCursorImage no such image: %d\n", r); drag("with it");
    r = cursor ? cursor(0, 0, 0, 0) : -1; printf("ImageList_SetDragCursorImage NULL: %d\n", r); drag("with it");
    { typedef HIMAGELIST (WINAPI *GET)(POINT *, POINT *); GET g = (GET)GetProcAddress(cc, "ImageList_GetDragImage");
      if (g) { HIMAGELIST x = g(0, &h), y = g(&p, 0); printf("ImageList_GetDragImage the same list %d, the program's %d\n", x == y, x == a); } }
    r = ImageList_DragLeave(w); printf("ImageList_DragLeave: %d\n", r); drag("left");
    r = ImageList_DragMove(80, 90); printf("ImageList_DragMove outside: %d\n", r); drag("moved outside");
    ImageList_EndDrag(); drag("after EndDrag");
    r = ImageList_BeginDrag(a, 7, 1, 1); printf("ImageList_BeginDrag no such image: %d\n", r); drag("then"); ImageList_EndDrag();
    r = ImageList_BeginDrag(0, 0, 1, 1); printf("ImageList_BeginDrag NULL: %d\n", r); drag("then"); ImageList_EndDrag();
    r = ImageList_DragMove(1, 2); printf("ImageList_DragMove no drag: %d\n", r);
    r = ImageList_DragEnter(w, 3, 4); printf("ImageList_DragEnter no drag: %d\n", r); drag("then"); ImageList_DragLeave(w);
    r = ImageList_BeginDrag(a, 0, 2, 3); drag("in the next drag"); ImageList_EndDrag();

    /* 390 (list, first, count, RGBQUADs). */
    {
        static const UINT depths[] = {1, 4, 8, 24, 32};
        RGBQUAD q[4] = {{1, 2, 3, 0}, {10, 20, 30, 0}, {0, 0, 200, 0}, {0, 200, 0, 0}};
        U u;
        for (i = 0; i < 5; i++) {
            HIMAGELIST l = ImageList_Create(16, 16, depths[i] == 1 ? 0 : depths[i], 1, 1);
            u = call(390, 4, A(l), A(0), A(4), A(q)); printf("390 of a list of %u bits: %d%s\n", depths[i], (int)u, f_());
            if (i == 2) {
                u = call(390, 4, A(l), A(254), A(4), A(q)); printf("390 from 254, four: %d%s\n", (int)u, f_());
                u = call(390, 4, A(l), A(0), A(0), A(q)); printf("390 none: %d%s\n", (int)u, f_());
            }
        }
        u = call(390, 4, A(0), A(0), A(4), A(q)); printf("390 NULL: %d%s\n", (int)u, f_());
    }
}

/* ---- DllGetVersion, RegisterClassNameW, LVM_GETVIEW -------------------- */

static void misc(void)
{
    static const DWORD sizes[] = {20, 32, 0, 16, 24, 40};
    static const WCHAR *const classes[] = {L"SysListView32", L"Button", L"msctls_progress32", L"NoSuchClass2263", L"", NULL};
    static const DWORD styles[] = {LVS_ICON, LVS_REPORT, LVS_SMALLICON, LVS_LIST};
    typedef HRESULT (CALLBACK *VERSION)(void *);
    typedef BOOL (WINAPI *REGISTER)(const WCHAR *);
    VERSION version = (VERSION)GetProcAddress(cc, "DllGetVersion");
    REGISTER reg = (REGISTER)GetProcAddress(cc, "RegisterClassNameW");
    int i;
    for (i = 0; i < 6 && version; i++) {
        DWORD v[12];
        HRESULT r;
        memset(v, 0xCC, sizeof v);
        v[0] = sizes[i];
        r = version(v);
        printf("DllGetVersion size %lu: %08lx: %lu.%lu.%lu platform %lx; then %08lx %08lx%08lx\n", sizes[i], r, v[1], v[2], v[3], v[4], v[5], v[7], v[6]);
    }
    if (version) __try { printf("DllGetVersion NULL: %08lx\n", version(0)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("DllGetVersion NULL: fault\n"); }
    printf("RegisterClassNameW %s\n", reg ? "found" : "not found");
    for (i = 0; i < 6 && reg; i++) {
        WNDCLASSW c;
        BOOL r = -1;
        SetLastError(0);
        __try { r = reg(classes[i]); } __except (EXCEPTION_EXECUTE_HANDLER) { r = -2; }
        printf("RegisterClassNameW %ls: %d error %lu", classes[i] ? classes[i] : L"(NULL)", r, GetLastError());
        r = classes[i] && GetClassInfoW(0, classes[i], &c); printf(" then the class is %s\n", r ? "there" : "not there");
        if (classes[i]) { SetLastError(0); r = reg(classes[i]); printf("  again: %d error %lu\n", r, GetLastError()); }
    }
    { INITCOMMONCONTROLSEX x = {sizeof x, 0xFFFF}; InitCommonControlsEx(&x); }
    for (i = 0; i < 4; i++) {
        HWND l = CreateWindowA("SysListView32", "", WS_POPUP | styles[i], 0, 0, 100, 100, 0, 0, 0, 0);
        printf("LVM_GETVIEW style %lx: %d", styles[i], (int)SendMessageA(l, LVM_FIRST + 143, 0, 0));
        printf(" LVM_SETVIEW 1: %d", (int)SendMessageA(l, LVM_FIRST + 142, 1, 0));
        printf(" then %d\n", (int)SendMessageA(l, LVM_FIRST + 143, 0, 0));
        DestroyWindow(l);
    }
}

/* ---- what the first round left open ------------------------------------ */

static void found(void)
{
    BYTE *base = (BYTE *)cc;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[0];
    IMAGE_EXPORT_DIRECTORY *d = (IMAGE_EXPORT_DIRECTORY *)(base + dir.VirtualAddress);
    DWORD *functions = (DWORD *)(base + d->AddressOfFunctions), i;
    for (i = 0; i < d->NumberOfFunctions; i++) {
        DWORD at = functions[i];
        if (!at) continue;
        printf("found %lu: %s%s\n", d->Base + i, GetProcAddress(cc, MAKEINTRESOURCEA(d->Base + i)) ? "yes" : "no",
               at >= dir.VirtualAddress && at < dir.VirtualAddress + dir.Size ? " elsewhere's" : "");
    }
    {
        static const char *const unnamed[] = {"Alloc", "ReAlloc", "Free", "GetSize", "Str_GetPtrA", "Str_SetPtrA", "Str_GetPtrW", "Str_SetPtrW",
            "CreateMRUListA", "AddMRUStringA", "EnumMRUListA", "FindMRUStringA", "DelMRUString", "CreateMRUListLazyA", "AddMRUData", "FindMRUData",
            "FindMRUStringW", "CreateMRUListLazyW", "GetWindowSubclass", "CreateMRUListW", "FreeMRUList", "LoadIconMetric"};
        for (i = 0; i < sizeof unnamed / sizeof *unnamed; i++) printf("by name %s: %s\n", unnamed[i], GetProcAddress(cc, unnamed[i]) ? "yes" : "no");
    }
}

static int CALLBACK merge_compare(void *a, void *b, LPARAM l)
{
    printf(" (%d?%d,%d)", (int)(INT_PTR)a, (int)(INT_PTR)b, (int)l);
    return (int)(INT_PTR)a / 10 - (int)(INT_PTR)b / 10;
}

static struct dsa *structs(int n, ...);
static int CALLBACK dsa_compare(const int *a, const int *b, LPARAM l) { (void)l; return *a / 10 - *b / 10; }

static void set_value(const WCHAR *name, const WCHAR *text)
{
    HKEY k;
    RegCreateKeyA(HKEY_CURRENT_USER, "Software\\r63\\list", &k);
    RegSetValueExW(k, name, 0, REG_SZ, (const BYTE *)text, (lstrlenW(text) + 1) * 2);
    RegCloseKey(k);
}

static int CALLBACK mru_cmpa(const char *a, const char *b) { printf(" {%s?%s}", a, b); return lstrcmpA(a, b); }

static void more(void)
{
    static const int grows[] = {1, 8, 10, 100, 300};
    static const WCHAR *const orders[] = {L"abc", L"ca", L"cab", L"ba", L"ab", L"aab", L"axb", L"abz", L"ABC", L""};
    static const char *const classes[] = {"msctls_progress32", "ComboBoxEx32", "ToolbarWindow32", "msctls_statusbar32", "SysListView32", "SysTabControl32",
        "SysTreeView32", "tooltips_class32", "ReBarWindow32", "SysHeader32", "SysDateTimePick32", "SysMonthCal32", "msctls_updown32", "msctls_trackbar32",
        "msctls_hotkey32", "SysAnimate32", "SysIPAddress32", "SysPager", "NativeFontCtl", "SysLink", "Button", "Edit", "Static", "ListBox", "ComboBox",
        "ComboLBox", "ScrollBar", "#32770", "MDIClient", "DropDown", "msctls_netaddress", "RichEdit20W", "syslistview32"};
    struct mruinfo mi = {sizeof mi, 3, 0, HKEY_CURRENT_USER, L"Software\\r63\\list", NULL};
    struct dpa *d;
    U h, r;
    int i, j, k, slot, last;
    for (i = 0; i < 5; i++) {
        printf("DPA room with grow %d:", grows[i]);
        d = (struct dpa *)call(328, 1, A(grows[i]));
        for (j = 0, last = 0; j < 1500; j++) {
            call(334, 3, A(d), A(0x7fffffff), A(1));
            k = (int)(HeapSize(GetProcessHeap(), 0, d->items) / sizeof(void *));
            if (k != last) printf(" %d:%d", d->count, k);
            last = k;
        }
        for (j = 1499; j >= 0; j--) {
            call(336, 2, A(d), A(j));
            k = d->items ? (int)(HeapSize(GetProcessHeap(), 0, d->items) / sizeof(void *)) : 0;
            if (k != last) printf(" down %d:%d", d->count, k);
            last = k;
        }
        printf("\n");
    }
    {
        struct dsa *s = structs(5, 31, 11, 32, 12, 5);
        typedef BOOL (WINAPI *SORT)(void *, void *, LPARAM);
        SORT sort = (SORT)GetProcAddress(cc, "DSA_Sort");
        if (sort) { r = sort(s, dsa_compare, 0); printf("DSA_Sort: %d", (int)r); show_dsa(s); }
    }
    d = filled(3, 11, 21, 31);
    printf("DPA_Merge asks:"); call(11, 6, A(d), A(filled(2, 12, 41)), A(1), A(merge_compare), A(merge_cb), A(5)); printf("\n");

    /* A list read from a key. */
    for (i = 0; i < 10; i++) for (j = 2; j < 5; j++) {
        RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
        set_value(L"a", L"one"); set_value(L"b", L"two"); set_value(L"c", L"three"); set_value(L"MRUList", orders[i]);
        mi.max = j; h = call(400, 1, A(&mi)); printf("read '%ls' with room for %d,", orders[i], j); enum_w(h);
        r = call(401, 2, A(h), A(L"new")); printf("  new: %d", (int)r); show_key(); call(152, 1, A(h));
    }
    /* Room for none, flags 2 and deleting, a string in a binary list. */
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
    mi.max = 0; h = call(400, 1, A(&mi)); r = call(401, 2, A(h), A(L"x")); printf("room for none: add %d%s", (int)r, f_()); show_key(); call(152, 1, A(h));
    mi.max = 3; mi.flags = 2; h = call(400, 1, A(&mi));
    call(401, 2, A(h), A(L"one")); call(401, 2, A(h), A(L"two")); r = call(401, 2, A(h), A(L"one")); printf("flags 2: again %d", (int)r); show_key();
    r = call(156, 2, A(h), A(0)); printf("deleted 0: %d", (int)r); show_key();
    r = call(156, 2, A(h), A(-1)); printf("deleted -1: %d", (int)r); show_key();
    call(152, 1, A(h)); printf("freed"); show_key();
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
    mi.flags = 1; h = call(400, 1, A(&mi));
    r = call(167, 3, A(h), A("\4\5"), A(2)); printf("binary 4 5: %d\n", (int)r);
    r = call(167, 3, A(h), A("\4\5\6"), A(3)); printf("binary 4 5 6: %d\n", (int)r);
    r = call(167, 3, A(h), A("\4"), A(1)); printf("binary 4: %d", (int)r); show_key();
    r = call(403, 4, A(h), A(0), A(0), A(0)); printf("binary count %d\n", (int)r);
    r = call(167, 3, A(h), A("\7"), A(0)); printf("binary of no bytes: %d%s", (int)r, f_()); show_key();
    call(152, 1, A(h));
    for (i = 0; i < 4; i++) {
        static const char data[] = "\4\5\6\7";
        slot = 77; h = call(404, 4, A(&mi), A(data), A(i), A(&slot)); printf("lazy binary of %d bytes: slot %d\n", i, slot);
        if (i == 3) { r = call(167, 3, A(h), A(data), A(3)); printf("then added: %d", (int)r); show_key(); r = call(403, 4, A(h), A(-1), A(0), A(0)); printf("items %d\n", (int)r); }
        call(152, 1, A(h));
    }
    slot = 77; h = call(157, 4, A(&mi), A("\4\5\6"), A(3), A(&slot)); printf("lazy A binary, a W key: %s slot %d\n", h ? "a list" : "NULL", slot);
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");
    mi.flags = 0; mi.subkey = "Software\\r63\\list"; mi.compare = mru_cmpa; h = call(151, 1, A(&mi));
    r = call(153, 2, A(h), A("one")); printf("A compare: %d", (int)r); r = call(153, 2, A(h), A("two")); printf(" %d", (int)r); r = call(153, 2, A(h), A("one")); printf(" %d\n", (int)r);
    r = call(401, 2, A(h), A(L"two")); printf("a W text in the A list: %d\n", (int)r);
    call(152, 1, A(h));
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\r63");

    /* 390: does it change the images there, and those added after? */
    for (i = 0; i < 2; i++) {
        static const UINT depths[] = {8, 4};
        RGBQUAD q[256];
        HIMAGELIST l = icons(16, 16, depths[i], 2);
        HDC dc = GetDC(0), m = CreateCompatibleDC(dc);
        HBITMAP b = CreateCompatibleBitmap(dc, 16, 16);
        HGDIOBJ old = SelectObject(m, b);
        for (j = 0; j < 3; j++) {
            ImageList_Draw(l, 0, m, 0, 0, ILD_NORMAL); printf("390 %u bits, %s: %06lx", depths[i], j == 0 ? "before" : j == 1 ? "after" : "one added", GetPixel(m, 3, 3));
            ImageList_Draw(l, j == 2 ? 2 : 1, m, 0, 0, ILD_NORMAL); printf(" %06lx\n", GetPixel(m, 3, 3));
            if (j == 0) { for (k = 0; k < 256; k++) { q[k].rgbRed = (BYTE)k; q[k].rgbGreen = (BYTE)(255 - k); q[k].rgbBlue = 99; q[k].rgbReserved = 0; }
                r = call(390, 4, A(l), A(0), A(256), A(q)); printf("390 of 256: %d%s\n", (int)r, f_()); }
            if (j == 1) { HBITMAP x = CreateCompatibleBitmap(dc, 16, 16); RECT all = {0, 0, 16, 16}; HBRUSH br = CreateSolidBrush(RGB(100, 150, 99));
                SelectObject(m, x); FillRect(m, &all, br); SelectObject(m, b); ImageList_Add(l, x, NULL); DeleteObject(br); DeleteObject(x); }
        }
        SelectObject(m, old); DeleteObject(b); DeleteDC(m); ReleaseDC(0, dc);
    }
    {
        typedef BOOL (WINAPI *REGISTER)(const WCHAR *);
        REGISTER reg = (REGISTER)GetProcAddress(cc, "RegisterClassNameW");
        for (i = 0; i < (int)(sizeof classes / sizeof *classes); i++) {
            WCHAR w[40];
            MultiByteToWideChar(CP_ACP, 0, classes[i], -1, w, 40);
            printf("RegisterClassNameW %s: %d\n", classes[i], reg ? reg(w) : -1);
        }
    }
}

int main(int argc, char **argv)
{
    static const struct { const char *name; void (*run)(void); } parts[] = {
        {"exports", exports}, {"alloc", alloc}, {"str", str}, {"dpa", dpa}, {"dsa", dsa}, {"stream", stream},
        {"mru", mru}, {"shl", shl}, {"image", image}, {"misc", misc},
        {"found", found}, {"more", more},
    };
    INITCOMMONCONTROLSEX x = {sizeof x, ICC_WIN95_CLASSES};
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    OleInitialize(NULL);
    if (argc > 1 && strcmp(argv[1], "misc")) InitCommonControlsEx(&x);
    cc = LoadLibraryA("comctl32.dll");
    for (i = 0; i < (int)(sizeof parts / sizeof *parts); i++)
        if (argc > 1 && !strcmp(argv[1], parts[i].name)) parts[i].run();
    print_pops();
    printf("done\n");
    return 0;
}
