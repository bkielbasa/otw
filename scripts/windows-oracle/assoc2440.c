/* assoc2440.c: what Windows answers about default programs (#2440, #2441):
 * AssocQueryStringA/W (command, executable, friendly names) for extensions,
 * classes and URL schemes that are registered or not, SHAssocEnumHandlers
 * and SHAssocEnumHandlersForProtocolByApplication, and
 * IApplicationAssociationRegistration (QueryCurrentDefault,
 * QueryAppIsDefault, QueryAppIsDefaultAll, SetAppAsDefault,
 * SetAppAsDefaultAll) and IApplicationAssociationRegistrationUI for a test
 * application.
 *
 *   cl /nologo /W3 assoc2440.c shell32.lib advapi32.lib user32.lib ole32.lib shlwapi.lib uuid.lib
 *   assoc2440.exe WORKDIR        (WORKDIR: an empty folder of its own)
 *
 * What it makes, and removes again: files named a4* in WORKDIR, and under
 * HKEY_CURRENT_USER keys named a4* and .a4* in Software\Classes, the value
 * A40App of Software\RegisteredApplications, Software\A40App, and .a4* and
 * a4* keys of the user's choices (FileExts, UrlAssociations). It changes
 * nothing of the defaults the machine has: ClearUserAssociations is not
 * called.
 */
#define _CRT_SECURE_NO_WARNINGS
#define COBJMACROS
#include <windows.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <objbase.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CLASSES "Software\\Classes\\"
#define FILE_EXTS "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\"
#define URL_ASSOC "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\"

static char work[MAX_PATH];

/* ---- the registry ---- */
static void set(const char *key, const char *name, const char *text)
{
    HKEY k;
    if (RegCreateKeyExA(HKEY_CURRENT_USER, key, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL)) {
        printf("! cannot make %s\n", key);
        return;
    }
    RegSetValueExA(k, name, 0, REG_SZ, (const BYTE *)text, (DWORD)strlen(text) + 1);
    RegCloseKey(k);
}

static void set_none(const char *key, const char *name)
{
    HKEY k;
    if (RegCreateKeyExA(HKEY_CURRENT_USER, key, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL)) return;
    RegSetValueExA(k, name, 0, REG_NONE, NULL, 0);
    RegCloseKey(k);
}

static void drop(const char *key)
{
    SHDeleteKeyA(HKEY_CURRENT_USER, key);
}

static void drop_value(const char *key, const char *name)
{
    HKEY k;
    if (RegOpenKeyExA(HKEY_CURRENT_USER, key, 0, KEY_ALL_ACCESS, &k)) return;
    RegDeleteValueA(k, name);
    RegCloseKey(k);
}

/* The value `name` of an HKCU key, "(none)" when it is not there. */
static const char *got(const char *key, const char *name)
{
    static char text[600];
    DWORD size = sizeof text, kind;
    HKEY k;
    strcpy(text, "(none)");
    if (RegOpenKeyExA(HKEY_CURRENT_USER, key, 0, KEY_READ, &k)) return text;
    if (RegQueryValueExA(k, name, NULL, &kind, (BYTE *)text, &size)) strcpy(text, "(none)");
    RegCloseKey(k);
    return text;
}

/* ---- printing ---- */
/* `text` with WORKDIR written as <W>, in any case. */
static const char *shown(const char *text)
{
    static char out[4][900];
    static int next;
    char *to = out[next++ & 3];
    size_t n = strlen(work), i = 0, o = 0;
    while (text[i] && o < 880) {
        if (n && !_strnicmp(text + i, work, n)) {
            strcpy(to + o, "<W>");
            o += 3;
            i += n;
        } else {
            to[o++] = text[i++];
        }
    }
    to[o] = 0;
    return to;
}

static const char *narrow(const WCHAR *text)
{
    static char out[4][900];
    static int next;
    char *to = out[next++ & 3];
    if (!text) return "(null)";
    WideCharToMultiByte(CP_ACP, 0, text, -1, to, 900, NULL, NULL);
    return to;
}

static const WCHAR *wide(const char *text)
{
    static WCHAR out[4][600];
    static int next;
    WCHAR *to = out[next++ & 3];
    if (!text) return NULL;
    MultiByteToWideChar(CP_ACP, 0, text, -1, to, 600);
    return to;
}

/* ---- AssocQueryString ---- */
static const struct { ASSOCSTR what; const char *name; } STRINGS[] = {
    { ASSOCSTR_COMMAND, "COMMAND" },
    { ASSOCSTR_EXECUTABLE, "EXECUTABLE" },
    { ASSOCSTR_FRIENDLYDOCNAME, "FRIENDLYDOCNAME" },
    { ASSOCSTR_FRIENDLYAPPNAME, "FRIENDLYAPPNAME" },
};

/* One query in both widths. `room`: -1 a buffer of 600, 0 no buffer (the
 * size asked), else a buffer of that many characters. */
static void query(DWORD flags, int which, const char *assoc, const char *verb, int room)
{
    char a[600];
    WCHAR w[600];
    DWORD size_a, size_w;
    HRESULT hr_a, hr_w;
    memset(a, '#', sizeof a);
    a[599] = 0;
    wmemset(w, L'#', 600);
    w[599] = 0;
    size_a = size_w = room < 0 ? 600 : (DWORD)room;
    hr_a = AssocQueryStringA(flags, STRINGS[which].what, assoc, verb, room ? a : NULL, &size_a);
    hr_w = AssocQueryStringW(flags, STRINGS[which].what, wide(assoc), wide(verb), room ? w : NULL, &size_w);
    if (!room || a[0] == '#') a[0] = 0;
    if (!room || w[0] == L'#') w[0] = 0;
    printf("query %s \"%s\" verb %s flags %lx room %d | A %08lx %lu \"%s\" | W %08lx %lu \"%s\"\n",
        STRINGS[which].name, assoc, verb ? verb : "(null)", flags, room,
        (unsigned long)hr_a, size_a, shown(a), (unsigned long)hr_w, size_w, shown(narrow(w)));
}

static void queries(const char *assoc)
{
    int i;
    for (i = 0; i < 4; i++) query(0, i, assoc, NULL, -1);
}

/* ---- SHAssocEnumHandlers ---- */
/* How many handlers `filter` gives for `ext`, and those of the probe's own
 * (a4*) by name, with whether each is recommended. */
static void handlers(const char *ext, ASSOC_FILTER filter)
{
    IEnumAssocHandlers *all = NULL;
    HRESULT hr = SHAssocEnumHandlers(wide(ext), filter, &all);
    int count = 0;
    char own[600] = "";
    if (SUCCEEDED(hr) && all) {
        IAssocHandler *one;
        ULONG fetched;
        while (IEnumAssocHandlers_Next(all, 1, &one, &fetched) == S_OK && fetched == 1) {
            WCHAR *name = NULL, *ui = NULL;
            count++;
            IAssocHandler_GetName(one, &name);
            IAssocHandler_GetUIName(one, &ui);
            if (name && StrStrIA(narrow(name), "a4") && strlen(own) < 400)
                sprintf(own + strlen(own), " [%s|%s|%s]", shown(narrow(name)), shown(narrow(ui)), IAssocHandler_IsRecommended(one) == S_OK ? "recommended" : "not recommended");
            CoTaskMemFree(name);
            CoTaskMemFree(ui);
            IAssocHandler_Release(one);
        }
        IEnumAssocHandlers_Release(all);
    }
    /* (The count with no filter is the machine's: every program it has.) */
    if (filter == ASSOC_FILTER_NONE) printf("handlers \"%s\" all | %08lx at least one %s | own%s\n", ext, (unsigned long)hr, count ? "yes" : "no", own[0] ? own : " none");
    else printf("handlers \"%s\" recommended | %08lx count %d | own%s\n", ext, (unsigned long)hr, count, own[0] ? own : " none");
}

static void protocol_handlers(const char *scheme)
{
    IEnumAssocHandlers *all = NULL;
    HRESULT hr = SHAssocEnumHandlersForProtocolByApplication(wide(scheme), &IID_IEnumAssocHandlers, (void **)&all);
    int count = 0;
    char own[600] = "";
    if (SUCCEEDED(hr) && all) {
        IAssocHandler *one;
        ULONG fetched;
        while (IEnumAssocHandlers_Next(all, 1, &one, &fetched) == S_OK && fetched == 1) {
            WCHAR *name = NULL, *ui = NULL;
            count++;
            IAssocHandler_GetName(one, &name);
            IAssocHandler_GetUIName(one, &ui);
            if (strlen(own) < 400) sprintf(own + strlen(own), " [%s|%s]", shown(narrow(name)), shown(narrow(ui)));
            CoTaskMemFree(name);
            CoTaskMemFree(ui);
            IAssocHandler_Release(one);
        }
        IEnumAssocHandlers_Release(all);
    }
    printf("protocol handlers \"%s\" | %08lx count %d |%s\n", scheme, (unsigned long)hr, count, own[0] ? own : " none");
}

/* ---- IApplicationAssociationRegistration ---- */
static IApplicationAssociationRegistration *registration;

static const char *LEVELS[] = { "machine", "effective", "user" };
static const char *TYPES[] = { "extension", "protocol", "client", "mime" };

static void current(const char *what, ASSOCIATIONTYPE type)
{
    int level;
    printf("current %s \"%s\"", TYPES[type], what);
    for (level = 0; level < 3; level++) {
        WCHAR *class = (WCHAR *)(UINT_PTR)0x1234;
        HRESULT hr = IApplicationAssociationRegistration_QueryCurrentDefault(registration, wide(what), type, (ASSOCIATIONLEVEL)level, &class);
        printf(" | %s %08lx \"%s\"", LEVELS[level], (unsigned long)hr, class == (WCHAR *)(UINT_PTR)0x1234 ? "(untouched)" : narrow(class));
        if (SUCCEEDED(hr)) CoTaskMemFree(class);
    }
    printf("\n");
}

static void is_default(const char *what, ASSOCIATIONTYPE type, const char *app)
{
    int level;
    printf("is default %s \"%s\" app \"%s\"", TYPES[type], what, app);
    for (level = 0; level < 3; level++) {
        BOOL yes = 77;
        HRESULT hr = IApplicationAssociationRegistration_QueryAppIsDefault(registration, wide(what), type, (ASSOCIATIONLEVEL)level, wide(app), &yes);
        printf(" | %s %08lx %d", LEVELS[level], (unsigned long)hr, yes);
    }
    printf("\n");
}

static void is_default_all(const char *app)
{
    int level;
    printf("is default all app \"%s\"", app);
    for (level = 0; level < 3; level++) {
        BOOL yes = 77;
        HRESULT hr = IApplicationAssociationRegistration_QueryAppIsDefaultAll(registration, (ASSOCIATIONLEVEL)level, wide(app), &yes);
        printf(" | %s %08lx %d", LEVELS[level], (unsigned long)hr, yes);
    }
    printf("\n");
}

static void choice_now(const char *what)
{
    char key[300];
    sprintf(key, "%s%s\\UserChoice", what[0] == '.' ? FILE_EXTS : URL_ASSOC, what);
    printf("choice \"%s\" | ProgId \"%s\" | Hash %s\n", what, got(key, "ProgId"), strcmp(got(key, "Hash"), "(none)") ? "there" : "none");
}

static void set_default(const char *app, const char *what, ASSOCIATIONTYPE type)
{
    HRESULT hr = IApplicationAssociationRegistration_SetAppAsDefault(registration, wide(app), wide(what), type);
    printf("set default app \"%s\" %s \"%s\" | %08lx\n", app, TYPES[type], what, (unsigned long)hr);
    choice_now(what);
}

/* ---- the page: ended when it does not return ---- */
static DWORD WINAPI give_up(void *p)
{
    (void)p;
    Sleep(20000);
    printf(" waits\n");
    fflush(stdout);
    ExitProcess(0);
}

static void clean(void)
{
    static const char *CLASS_KEYS[] = { ".a40", ".a41", ".a42", ".a43", ".a44", ".a45", ".a46", ".a47", ".a48", "a40doc", "a42doc", "a45doc", "a40url", "a40link", "a42link", "a43link", "Applications\\a45app.exe", "Applications\\a40app.exe" };
    static const char *CHOICES[] = { ".a40", ".a41", ".a42", ".a43", ".a44", ".a45", ".a46", ".a47" };
    static const char *LINKS[] = { "a40link", "a41link", "a42link", "a43link" };
    char key[300];
    int i;
    for (i = 0; i < (int)(sizeof CLASS_KEYS / sizeof *CLASS_KEYS); i++) {
        sprintf(key, CLASSES "%s", CLASS_KEYS[i]);
        drop(key);
    }
    for (i = 0; i < (int)(sizeof CHOICES / sizeof *CHOICES); i++) {
        sprintf(key, FILE_EXTS "%s", CHOICES[i]);
        drop(key);
    }
    for (i = 0; i < (int)(sizeof LINKS / sizeof *LINKS); i++) {
        sprintf(key, URL_ASSOC "%s", LINKS[i]);
        drop(key);
    }
    drop("Software\\A40App");
    drop_value("Software\\RegisteredApplications", "A40App");
}

int main(int argc, char **argv)
{
    char self[MAX_PATH], path[MAX_PATH], command[700];
    HRESULT hr;
    IApplicationAssociationRegistrationUI *page = NULL;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc < 2) {
        printf("usage: assoc2440 WORKDIR\n");
        return 2;
    }
    GetFullPathNameA(argv[1], sizeof work, work, NULL);
    GetModuleFileNameA(NULL, self, sizeof self);
    printf("# assoc2440: %d-bit\n", (int)sizeof(void *) * 8);
    clean();

    /* The programs: a copy of the probe each (no version resource). */
    sprintf(path, "%s\\a40app.exe", work);
    CopyFileA(self, path, FALSE);
    sprintf(path, "%s\\a45app.exe", work);
    CopyFileA(self, path, FALSE);

    /* .a40: class a40doc, opened and edited by a40app.exe. */
    set(CLASSES ".a40", "", "a40doc");
    set(CLASSES "a40doc", "", "A40 Document");
    sprintf(command, "\"%s\\a40app.exe\" \"%%1\"", work);
    set(CLASSES "a40doc\\shell\\open\\command", "", command);
    sprintf(command, "\"%s\\a40app.exe\" /e \"%%1\"", work);
    set(CLASSES "a40doc\\shell\\edit\\command", "", command);
    /* .a41: nothing at all.  .a42: a class whose program is gone. */
    set(CLASSES ".a42", "", "a42doc");
    sprintf(command, "\"%s\\a42gone.exe\" \"%%1\"", work);
    set(CLASSES "a42doc\\shell\\open\\command", "", command);
    /* .a43: no class, only OpenWithProgids naming a40doc. */
    set_none(CLASSES ".a43\\OpenWithProgids", "a40doc");
    /* .a44: no class; the application's capabilities name a40doc for it. */
    /* .a45: class a45doc, an unquoted command with arguments; the program
     * has a FriendlyAppName under Applications. */
    set(CLASSES ".a45", "", "a45doc");
    sprintf(command, "%s\\a45app.exe -o %%1", work);
    set(CLASSES "a45doc\\shell\\open\\command", "", command);
    set(CLASSES "Applications\\a45app.exe", "FriendlyAppName", "A45 Friendly");
    sprintf(command, "\"%s\\a45app.exe\" \"%%1\"", work);
    set(CLASSES "Applications\\a45app.exe\\shell\\open\\command", "", command);
    /* .a46: class a45doc, and a user's choice of a40doc without a hash. */
    set(CLASSES ".a46", "", "a45doc");
    set(FILE_EXTS ".a46\\UserChoice", "ProgId", "a40doc");
    /* .a47: no class; OpenWithList names a45app.exe. */
    set(CLASSES ".a47\\OpenWithList\\a45app.exe", "", "");

    /* a40link: a URL protocol.  a41link: nothing.  a42link: a class with a
     * command but no URL Protocol value.  a43link: nothing but the
     * application's capabilities (class a40url). */
    set(CLASSES "a40link", "", "URL:A40 Link");
    set(CLASSES "a40link", "URL Protocol", "");
    sprintf(command, "\"%s\\a40app.exe\" -url \"%%1\"", work);
    set(CLASSES "a40link\\shell\\open\\command", "", command);
    set(CLASSES "a42link\\shell\\open\\command", "", command);
    set(CLASSES "a40url", "", "A40 URL");
    set(CLASSES "a40url", "URL Protocol", "");
    /* (Its own command, so that it shows which class opens a40link.) */
    sprintf(command, "\"%s\\a45app.exe\" -app \"%%1\"", work);
    set(CLASSES "a40url\\shell\\open\\command", "", command);

    /* The application. */
    set("Software\\RegisteredApplications", "A40App", "Software\\A40App\\Capabilities");
    set("Software\\A40App\\Capabilities", "ApplicationName", "A40 Application");
    set("Software\\A40App\\Capabilities", "ApplicationDescription", "The probe's test application");
    set("Software\\A40App\\Capabilities\\FileAssociations", ".a40", "a40doc");
    set("Software\\A40App\\Capabilities\\FileAssociations", ".a44", "a40doc");
    /* (.a48: class a45doc, and the application's capabilities name a40doc.) */
    set(CLASSES ".a48", "", "a45doc");
    set("Software\\A40App\\Capabilities\\FileAssociations", ".a48", "a40doc");
    set("Software\\A40App\\Capabilities\\URLAssociations", "a40link", "a40url");
    set("Software\\A40App\\Capabilities\\URLAssociations", "a43link", "a40url");
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);

    hr = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    printf("# CoInitializeEx %08lx\n", (unsigned long)hr);

    /* ---- AssocQueryString ---- */
    queries(".a40");
    queries("a40doc");
    queries(".a41");
    queries(".a42");
    queries(".a43");
    queries(".a44");
    queries(".a45");
    queries(".a46");
    queries(".a47");
    queries("a40link");
    queries("a41link");
    queries("a42link");
    queries("a43link");
    queries("a40url");
    sprintf(path, "%s\\some.a40", work);
    queries(path);
    queries("a45app.exe");
    /* Verbs. */
    query(0, 0, ".a40", "open", -1);
    query(0, 0, ".a40", "edit", -1);
    query(0, 1, ".a40", "edit", -1);
    query(0, 0, ".a40", "print", -1);
    query(0, 1, ".a40", "print", -1);
    query(0, 0, ".A40", NULL, -1);
    /* Flags: ASSOCF_NOTRUNCATE, ASSOCF_VERIFY, ASSOCF_INIT_IGNOREUNKNOWN,
     * ASSOCF_NOUSERSETTINGS, ASSOCF_INIT_DEFAULTTOSTAR. */
    query(ASSOCF_VERIFY, 1, ".a42", NULL, -1);
    query(ASSOCF_VERIFY, 0, ".a42", NULL, -1);
    query(ASSOCF_INIT_IGNOREUNKNOWN, 1, ".a41", NULL, -1);
    query(ASSOCF_INIT_IGNOREUNKNOWN, 0, ".a41", NULL, -1);
    query(ASSOCF_INIT_IGNOREUNKNOWN, 4 - 1, ".a41", NULL, -1);
    query(ASSOCF_INIT_DEFAULTTOSTAR, 1, ".a41", NULL, -1);
    query(ASSOCF_NOUSERSETTINGS, 1, ".a46", NULL, -1);
    /* The buffer: none, too small, too small with ASSOCF_NOTRUNCATE. */
    query(0, 1, ".a40", NULL, 0);
    query(0, 1, ".a40", NULL, 5);
    query(ASSOCF_NOTRUNCATE, 1, ".a40", NULL, 5);
    query(0, 3, ".a40", NULL, 0);
    query(0, 3, ".a40", NULL, 5);
    query(ASSOCF_NOTRUNCATE, 3, ".a40", NULL, 5);
    {
        /* No size, and no association. */
        char a[40] = "#";
        DWORD size = 40;
        printf("query no size | A %08lx\n", (unsigned long)AssocQueryStringA(0, ASSOCSTR_EXECUTABLE, ".a40", NULL, a, NULL));
        printf("query no assoc | A %08lx %lu\n", (unsigned long)AssocQueryStringA(0, ASSOCSTR_EXECUTABLE, NULL, NULL, a, &size), size);
        size = 40;
        printf("query empty assoc | A %08lx %lu\n", (unsigned long)AssocQueryStringA(0, ASSOCSTR_EXECUTABLE, "", NULL, a, &size), size);
    }

    /* ---- SHAssocEnumHandlers ---- */
    handlers(".a40", ASSOC_FILTER_RECOMMENDED);
    handlers(".a40", ASSOC_FILTER_NONE);
    handlers(".a41", ASSOC_FILTER_RECOMMENDED);
    handlers(".a41", ASSOC_FILTER_NONE);
    handlers(".a42", ASSOC_FILTER_RECOMMENDED);
    handlers(".a43", ASSOC_FILTER_RECOMMENDED);
    handlers(".a44", ASSOC_FILTER_RECOMMENDED);
    handlers(".a45", ASSOC_FILTER_RECOMMENDED);
    handlers(".a47", ASSOC_FILTER_RECOMMENDED);
    handlers("a40", ASSOC_FILTER_RECOMMENDED);
    handlers("", ASSOC_FILTER_RECOMMENDED);
    protocol_handlers("a40link");
    protocol_handlers("a41link");
    protocol_handlers("a43link");

    /* ---- IApplicationAssociationRegistration ---- */
    hr = CoCreateInstance(&CLSID_ApplicationAssociationRegistration, NULL, CLSCTX_INPROC, &IID_IApplicationAssociationRegistration, (void **)&registration);
    printf("# CoCreateInstance registration %08lx\n", (unsigned long)hr);
    if (SUCCEEDED(hr) && registration) {
        current(".a40", AT_FILEEXTENSION);
        current(".A40", AT_FILEEXTENSION);
        current("a40", AT_FILEEXTENSION);
        current(".a41", AT_FILEEXTENSION);
        current(".a42", AT_FILEEXTENSION);
        current(".a43", AT_FILEEXTENSION);
        current(".a44", AT_FILEEXTENSION);
        current(".a46", AT_FILEEXTENSION);
        current(".a48", AT_FILEEXTENSION);
        queries(".a48");
        handlers(".a48", ASSOC_FILTER_RECOMMENDED);
        current("a40link", AT_URLPROTOCOL);
        current("a41link", AT_URLPROTOCOL);
        current("a42link", AT_URLPROTOCOL);
        current("a43link", AT_URLPROTOCOL);
        current(".a40", AT_URLPROTOCOL);
        current("a40link", AT_FILEEXTENSION);
        current("A40Client", AT_STARTMENUCLIENT);
        current("application/x-a40", AT_MIMETYPE);
        is_default(".a40", AT_FILEEXTENSION, "A40App");
        is_default(".a44", AT_FILEEXTENSION, "A40App");
        is_default(".a45", AT_FILEEXTENSION, "A40App");
        is_default(".a41", AT_FILEEXTENSION, "A40App");
        is_default("a40link", AT_URLPROTOCOL, "A40App");
        is_default("a43link", AT_URLPROTOCOL, "A40App");
        is_default(".a40", AT_FILEEXTENSION, "A40Nobody");
        is_default_all("A40App");
        is_default_all("A40Nobody");
        /* Made the default: one association, an association it did not
         * register, an application that is not registered, then all. */
        choice_now(".a44");
        set_default("A40App", ".a44", AT_FILEEXTENSION);
        current(".a44", AT_FILEEXTENSION);
        is_default(".a44", AT_FILEEXTENSION, "A40App");
        queries(".a44");
        set_default("A40App", ".a45", AT_FILEEXTENSION);
        set_default("A40Nobody", ".a40", AT_FILEEXTENSION);
        set_default("A40App", "a43link", AT_URLPROTOCOL);
        current("a43link", AT_URLPROTOCOL);
        queries("a43link");
        hr = IApplicationAssociationRegistration_SetAppAsDefaultAll(registration, L"A40App");
        printf("set default all app \"A40App\" | %08lx\n", (unsigned long)hr);
        choice_now(".a40");
        choice_now(".a44");
        choice_now("a40link");
        choice_now("a43link");
        is_default_all("A40App");
        hr = IApplicationAssociationRegistration_SetAppAsDefaultAll(registration, L"A40Nobody");
        printf("set default all app \"A40Nobody\" | %08lx\n", (unsigned long)hr);
        IApplicationAssociationRegistration_Release(registration);
    }

    /* ---- the page ---- */
    hr = CoCreateInstance(&CLSID_ApplicationAssociationRegistrationUI, NULL, CLSCTX_INPROC, &IID_IApplicationAssociationRegistrationUI, (void **)&page);
    printf("# CoCreateInstance page %08lx\n", (unsigned long)hr);
    clean();
    if (SUCCEEDED(hr) && page) {
        CreateThread(NULL, 0, give_up, NULL, 0, NULL);
        printf("page \"A40Nobody\" |");
        hr = IApplicationAssociationRegistrationUI_LaunchAdvancedAssociationUI(page, L"A40Nobody");
        printf(" %08lx\n", (unsigned long)hr);
        set("Software\\RegisteredApplications", "A40App", "Software\\A40App\\Capabilities");
        set("Software\\A40App\\Capabilities", "ApplicationName", "A40 Application");
        set("Software\\A40App\\Capabilities\\FileAssociations", ".a40", "a40doc");
        printf("page \"A40App\" |");
        hr = IApplicationAssociationRegistrationUI_LaunchAdvancedAssociationUI(page, L"A40App");
        printf(" %08lx\n", (unsigned long)hr);
        choice_now(".a40");
        clean();
    }
    printf("# done\n");
    return 0;
}
