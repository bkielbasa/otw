/* Which UxTheme functions a program built with the Windows SDK imports
 * by ordinal, and what uxtheme.dll answers at those ordinals (#2069: Qt
 * 6.11's windowsvista style, linked against uxtheme.lib, imports
 * DrawThemeBackgroundEx as UxTheme.dll #47).
 *
 * Part 1 walks this program's own import table: for each UxTheme.dll
 * entry, "import NAME by-name" or "import NAME ordinal N" (the name found
 * by comparing the bound address with GetProcAddress by name).
 * Part 2, for every ordinal part 1 saw: the name uxtheme.dll's export
 * directory has at it (or "noname"), and whether GetProcAddress by that
 * ordinal gives the same address as by the function's name.
 * Part 3: the export directory's counts (Base, NumberOfFunctions,
 * NumberOfNames).
 *
 * cl /nologo /W3 uxord2069.c uxtheme.lib user32.lib gdi32.lib */
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>

#define F(name) { #name, (FARPROC)name }
static const struct { const char *name; FARPROC address; } functions[] = {
    F(OpenThemeData), F(OpenThemeDataEx), F(OpenThemeDataForDpi), F(CloseThemeData),
    F(DrawThemeBackground), F(DrawThemeBackgroundEx), F(DrawThemeText), F(DrawThemeTextEx),
    F(DrawThemeEdge), F(DrawThemeIcon), F(DrawThemeParentBackground), F(DrawThemeParentBackgroundEx),
    F(GetThemeBackgroundContentRect), F(GetThemeBackgroundExtent), F(GetThemeBackgroundRegion),
    F(GetThemePartSize), F(GetThemeTextExtent), F(GetThemeTextMetrics), F(HitTestThemeBackground),
    F(IsThemePartDefined), F(IsThemeBackgroundPartiallyTransparent), F(GetThemeColor),
    F(GetThemeMetric), F(GetThemeString), F(GetThemeBool), F(GetThemeInt), F(GetThemeEnumValue),
    F(GetThemePosition), F(GetThemeFont), F(GetThemeRect), F(GetThemeMargins), F(GetThemeIntList),
    F(GetThemePropertyOrigin), F(SetWindowTheme), F(SetWindowThemeAttribute), F(GetThemeFilename),
    F(GetThemeSysColor), F(GetThemeSysColorBrush), F(GetThemeSysBool), F(GetThemeSysSize),
    F(GetThemeSysFont), F(GetThemeSysString), F(GetThemeSysInt), F(IsThemeActive), F(IsAppThemed),
    F(GetWindowTheme), F(EnableThemeDialogTexture), F(IsThemeDialogTextureEnabled),
    F(GetThemeAppProperties), F(SetThemeAppProperties), F(GetCurrentThemeName),
    F(GetThemeDocumentationProperty), F(EnableTheming), F(GetThemeBitmap), F(GetThemeStream),
    F(GetThemeTransitionDuration), F(BufferedPaintInit), F(BufferedPaintUnInit),
    F(BeginBufferedPaint), F(EndBufferedPaint), F(GetBufferedPaintTargetRect),
    F(GetBufferedPaintTargetDC), F(GetBufferedPaintDC), F(GetBufferedPaintBits),
    F(BufferedPaintClear), F(BufferedPaintSetAlpha), F(BufferedPaintStopAllAnimations),
    F(BeginBufferedAnimation), F(EndBufferedAnimation), F(BufferedPaintRenderAnimation),
    F(IsCompositionActive), F(BeginPanningFeedback), F(UpdatePanningFeedback), F(EndPanningFeedback),
};
#define COUNT (sizeof functions / sizeof functions[0])

static WORD seen[COUNT];
static int seen_index[COUNT];
static int seen_count;

int main(void) {
    HMODULE self = GetModuleHandleW(NULL), ux = GetModuleHandleW(L"uxtheme.dll");
    BYTE *base = (BYTE *)self, *uxbase;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    IMAGE_IMPORT_DESCRIPTOR *desc = (IMAGE_IMPORT_DESCRIPTOR *)(base + dir.VirtualAddress);
    IMAGE_EXPORT_DIRECTORY *exports;
    DWORD *names, *funcs;
    WORD *ordinals;
    int i, k;
    volatile FARPROC keep = 0;
    for (i = 0; i < (int)COUNT; i++)
        keep = functions[i].address;
    (void)keep;
    if (!ux) ux = LoadLibraryW(L"uxtheme.dll");
    printf("UxTheme imports of a program linked with uxtheme.lib (#2069)\n");
    for (; desc->Name; desc++) {
        IMAGE_THUNK_DATA *original, *bound;
        if (_stricmp((char *)(base + desc->Name), "UxTheme.dll") != 0)
            continue;
        original = (IMAGE_THUNK_DATA *)(base + desc->OriginalFirstThunk);
        bound = (IMAGE_THUNK_DATA *)(base + desc->FirstThunk);
        for (; original->u1.AddressOfData; original++, bound++) {
            const char *name = "?";
            int which = -1;
            for (k = 0; k < (int)COUNT; k++) {
                FARPROC p = GetProcAddress(ux, functions[k].name);
                if (p && (ULONG_PTR)p == (ULONG_PTR)bound->u1.Function) {
                    name = functions[k].name;
                    which = k;
                    break;
                }
            }
            if (IMAGE_SNAP_BY_ORDINAL(original->u1.Ordinal)) {
                WORD ordinal = (WORD)IMAGE_ORDINAL(original->u1.Ordinal);
                printf("import %s ordinal %u\n", name, ordinal);
                if (seen_count < (int)COUNT) {
                    seen[seen_count] = ordinal;
                    seen_index[seen_count++] = which;
                }
            } else {
                IMAGE_IMPORT_BY_NAME *byname = (IMAGE_IMPORT_BY_NAME *)(base + original->u1.AddressOfData);
                printf("import %s by-name%s\n", (char *)byname->Name, strcmp((char *)byname->Name, name) ? " (address differs)" : "");
            }
        }
    }
    uxbase = (BYTE *)ux;
    nt = (IMAGE_NT_HEADERS *)(uxbase + ((IMAGE_DOS_HEADER *)uxbase)->e_lfanew);
    exports = (IMAGE_EXPORT_DIRECTORY *)(uxbase + nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT].VirtualAddress);
    names = (DWORD *)(uxbase + exports->AddressOfNames);
    funcs = (DWORD *)(uxbase + exports->AddressOfFunctions);
    ordinals = (WORD *)(uxbase + exports->AddressOfNameOrdinals);
    for (i = 0; i < seen_count; i++) {
        const char *at = "noname";
        WORD index = (WORD)(seen[i] - exports->Base);
        FARPROC by_ordinal = GetProcAddress(ux, MAKEINTRESOURCEA(seen[i]));
        FARPROC by_name = seen_index[i] >= 0 ? GetProcAddress(ux, functions[seen_index[i]].name) : NULL;
        for (k = 0; k < (int)exports->NumberOfNames; k++)
            if (ordinals[k] == index)
                at = (char *)(uxbase + names[k]);
        printf("export ordinal %u name %s; GetProcAddress by ordinal %s by name of %s; rva %s\n", seen[i], at,
               by_ordinal == NULL ? "NULL" : (by_ordinal == by_name ? "==" : "!="),
               seen_index[i] >= 0 ? functions[seen_index[i]].name : "?",
               index < exports->NumberOfFunctions && funcs[index] ? "set" : "0");
    }
    printf("exports Base %lu NumberOfFunctions %lu NumberOfNames %lu\n", exports->Base, exports->NumberOfFunctions, exports->NumberOfNames);
    return 0;
}
