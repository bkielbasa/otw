/* CRYPT32's LRU cache in a 64-bit program (#2028): the configuration's
 * layout, and whether the identifier, the data, the contexts and the
 * variables that take the handles, all above 4 GiB, are taken whole and
 * come back whole to the program's functions. crypt431.c measured the
 * order of the callbacks, 32-bit.
 *
 * Built: cl /nologo /W3 lru2028.c crypt32.lib
 */
#include <windows.h>
#include <wincrypt.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

typedef struct {
    DWORD flags;
    void(WINAPI *free_data)(void *);
    DWORD(WINAPI *hash)(CRYPT_DATA_BLOB *);
    void(WINAPI *removed)(void *, void *);
    DWORD buckets;
    DWORD max_entries;
} LRU_CONFIG;

typedef BOOL(WINAPI *CreateCache)(LRU_CONFIG *, HANDLE *);
typedef void(WINAPI *FreeCache)(HANDLE, DWORD, void *);
typedef BOOL(WINAPI *CreateEntry)(HANDLE, CRYPT_DATA_BLOB *, void *, HANDLE *);
typedef void(WINAPI *InsertEntry)(HANDLE, void *);
typedef void(WINAPI *RemoveEntry)(HANDLE, DWORD, void *);
typedef void(WINAPI *ReleaseEntry)(HANDLE);
typedef void *(WINAPI *EntryData)(HANDLE);
typedef void *(WINAPI *FindEntryData)(HANDLE, CRYPT_DATA_BLOB *, HANDLE *);
typedef HANDLE(WINAPI *FindEntry)(HANDLE, CRYPT_DATA_BLOB *);

/* What the program gives, in one block (above 4 GiB in a 64-bit one). */
typedef struct {
    LRU_CONFIG config;
    CRYPT_DATA_BLOB id;
    BYTE bytes[8];
    char data[4][16];
    char context[3][16];
    struct {
        ULONG_PTR value;
        ULONG_PTR after;
    } out;
} GIVEN;

static GIVEN *g;

/* A pointer by its place in the block: never the address itself. */
static const char *place(void *p)
{
    static char text[2][32];
    static int turn;
    char *to = text[turn ^= 1];
    int i;
    if (!p)
        return "NULL";
    for (i = 0; i < 4; i++)
        if (p == g->data[i])
            return sprintf(to, "data%d", i), to;
    for (i = 0; i < 3; i++)
        if (p == g->context[i])
            return sprintf(to, "context%d", i), to;
    return p == &g->id ? "id" : "other";
}

static void WINAPI on_free(void *data) { printf("  free(%s)\n", place(data)); }

static DWORD WINAPI on_hash(CRYPT_DATA_BLOB *id)
{
    printf("  hash(%s) bytes %d\n", place(id), id->pbData == g->bytes);
    return id->pbData[0];
}

static void WINAPI on_removed(void *data, void *context) { printf("  removed(%s, %s)\n", place(data), place(context)); }

/* The variable that takes a handle, before and after. */
static HANDLE *fresh(void)
{
    memset(&g->out, 0xAA, sizeof g->out);
    return (HANDLE *)&g->out.value;
}

static int written(void)
{
    BYTE *at = (BYTE *)&g->out;
    int i, last = 0;
    for (i = 0; i < (int)sizeof g->out; i++)
        if (at[i] != 0xAA)
            last = i + 1;
    return last;
}

static HANDLE cache;

static HANDLE entry(CreateEntry create, int i)
{
    HANDLE made;
    int ok;
    g->bytes[0] = (BYTE)('a' + i);
    printf("create entry %d\n", i);
    ok = create(cache, &g->id, g->data[i], fresh());
    made = (HANDLE)g->out.value;
    printf("  result %d, handle %d, bytes written %d\n", ok, made != 0, written());
    return made;
}

int main(void)
{
    HMODULE c = LoadLibraryA("crypt32.dll");
    CreateCache create = (CreateCache)GetProcAddress(c, "I_CryptCreateLruCache");
    FreeCache free_cache = (FreeCache)GetProcAddress(c, "I_CryptFreeLruCache");
    FreeCache flush = (FreeCache)GetProcAddress(c, "I_CryptFlushLruCache");
    CreateEntry create_entry = (CreateEntry)GetProcAddress(c, "I_CryptCreateLruEntry");
    InsertEntry insert = (InsertEntry)GetProcAddress(c, "I_CryptInsertLruEntry");
    RemoveEntry remove_entry = (RemoveEntry)GetProcAddress(c, "I_CryptRemoveLruEntry");
    ReleaseEntry release = (ReleaseEntry)GetProcAddress(c, "I_CryptReleaseLruEntry");
    EntryData data_of = (EntryData)GetProcAddress(c, "I_CryptGetLruEntryData");
    FindEntryData find_data = (FindEntryData)GetProcAddress(c, "I_CryptFindLruEntryData");
    FindEntry find = (FindEntry)GetProcAddress(c, "I_CryptFindLruEntry");
    LRU_CONFIG config = { 1, on_free, on_hash, on_removed, 3, 2 };
    HANDLE e[4], found;
    void *got;
    int ok;

    setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN64
    g = VirtualAlloc((void *)0x800000000, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
#endif
    if (!g)
        g = VirtualAlloc(NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    printf("pointer %d, block above 4 GiB %d\n", (int)sizeof(void *), (int)((ULONGLONG)(ULONG_PTR)g >> 32 != 0));
    printf("exports %d%d%d%d%d%d%d%d%d%d\n", !!create, !!free_cache, !!flush, !!create_entry, !!insert, !!remove_entry, !!release, !!data_of,
           !!find_data, !!find);
    if (!create || !free_cache || !flush || !create_entry || !insert || !remove_entry || !release || !data_of || !find_data || !find)
        return 1;
    printf("config free %d hash %d removed %d buckets %d max %d size %d\n", (int)offsetof(LRU_CONFIG, free_data), (int)offsetof(LRU_CONFIG, hash),
           (int)offsetof(LRU_CONFIG, removed), (int)offsetof(LRU_CONFIG, buckets), (int)offsetof(LRU_CONFIG, max_entries),
           (int)sizeof(LRU_CONFIG));
    g->config = config;
    g->id.cbData = 1;
    g->id.pbData = g->bytes;

    ok = create(&g->config, fresh());
    cache = (HANDLE)g->out.value;
    printf("create cache: result %d, handle %d, bytes written %d\n", ok, cache != 0, written());

    e[0] = entry(create_entry, 0);
    insert(e[0], NULL);
    printf("data of 0: %s\n", place(data_of(e[0])));
    release(e[0]);
    e[1] = entry(create_entry, 1);
    insert(e[1], NULL);
    release(e[1]);

    printf("find 0 with data\n");
    g->bytes[0] = 'a';
    got = find_data(cache, &g->id, fresh());
    printf("  %s, its entry %d, bytes written %d\n", place(got), (HANDLE)g->out.value == e[0], written());
    release((HANDLE)g->out.value);
    printf("find 1\n");
    g->bytes[0] = 'b';
    found = find(cache, &g->id);
    printf("  its entry %d\n", found == e[1]);
    release(found);
    printf("find none with data\n");
    g->bytes[0] = 'x';
    got = find_data(cache, &g->id, fresh());
    printf("  %s, entry %s, bytes written %d\n", place(got), g->out.value ? "set" : "NULL", written());

    e[2] = entry(create_entry, 2);
    printf("insert 2 with context0: full\n");
    insert(e[2], g->context[0]);
    printf("remove 2 with context1\n");
    remove_entry(e[2], 0, g->context[1]);
    printf("release 2\n");
    release(e[2]);
    printf("flush with context2\n");
    flush(cache, 0, g->context[2]);
    e[3] = entry(create_entry, 3);
    insert(e[3], NULL);
    printf("free the cache, flags 1, context2\n");
    free_cache(cache, 1, g->context[2]);
    printf("release 3\n");
    release(e[3]);
    printf("done\n");
    return 0;
}
