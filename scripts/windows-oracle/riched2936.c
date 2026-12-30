/* What a rich edit control keeps of the line ends in a text (#2936): the
   same texts (LF, CR, CR LF, CR CR LF, LF LF, CR LF CR LF) put into
   RichEdit20A (ANSI) and RICHEDIT50W (wide) with WM_SETTEXT, EM_SETTEXTEX,
   and EM_STREAMIN with SF_TEXT and SF_RTF, the stream read whole, one
   byte per callback, or with its first read cut to 1 or 2 bytes (a CR
   and its LF then come in two reads). Each line: the control's line count
   and its text read back, as hex units.
   `riched2936.exe`, no arguments. */
#include <windows.h>
#include <richedit.h>
#include <stdio.h>
#include <string.h>

static const struct {
    const char *name;
    const char *text;
} variants[] = {
    {"LF", "A\nB"},
    {"CR", "A\rB"},
    {"CRLF", "A\r\nB"},
    {"CRCRLF", "A\r\r\nB"},
    {"LFLF", "A\n\nB"},
    {"CRLFCRLF", "A\r\nB\r\nC"},
};
#define NV (sizeof variants / sizeof variants[0])

/* How a stream is read: the first read at most `first` bytes (0: any),
   and every read at most `each` (0: any). */
static const struct {
    const char *name;
    int first;
    int each;
} modes[] = {
    {"whole", 0, 0},
    {"first1", 1, 0},
    {"first2", 2, 0},
    {"bytes", 0, 1},
};
#define NM (sizeof modes / sizeof modes[0])

typedef struct {
    const BYTE *data;
    LONG len;
    LONG pos;
    int calls;
    int first;
    int each;
} Feed;

static DWORD CALLBACK feed(DWORD_PTR cookie, LPBYTE buffer, LONG cb, LONG *done)
{
    Feed *f = (Feed *)cookie;
    LONG n = f->len - f->pos;
    if (f->calls == 0 && f->first && n > f->first)
        n = f->first;
    if (f->each && n > f->each)
        n = f->each;
    if (n > cb)
        n = cb;
    if (n < 0)
        n = 0;
    memcpy(buffer, f->data + f->pos, (size_t)n);
    f->pos += n;
    f->calls++;
    *done = n;
    return 0;
}

static void hex_units(HWND h, int wide, char *out, size_t size)
{
    out[0] = 0;
    if (!wide) {
        char buf[256];
        int n, i;
        n = (int)SendMessageA(h, WM_GETTEXT, sizeof buf, (LPARAM)buf);
        for (i = 0; i < n && strlen(out) + 4 < size; i++) {
            char t[8];
            sprintf(t, "%s%02X", i ? " " : "", (unsigned char)buf[i]);
            strcat(out, t);
        }
    } else {
        WCHAR buf[256];
        int n, i;
        n = (int)SendMessageW(h, WM_GETTEXT, 256, (LPARAM)buf);
        for (i = 0; i < n && strlen(out) + 6 < size; i++) {
            char t[8];
            sprintf(t, "%s%04X", i ? " " : "", (unsigned)buf[i]);
            strcat(out, t);
        }
    }
    if (!out[0])
        strcpy(out, "-");
}

static void clear_text(HWND h, int wide)
{
    if (wide)
        SendMessageW(h, WM_SETTEXT, 0, (LPARAM)L"");
    else
        SendMessageA(h, WM_SETTEXT, 0, (LPARAM)"");
}

static void report(const char *control, const char *method, const char *mode, const char *variant, HWND h, int wide, int calls, DWORD error)
{
    char text[1024];
    hex_units(h, wide, text, sizeof text);
    printf("%s %-9s %-9s %-9s lines=%ld reads=%d err=%lu text=%s\n", control, method, mode, variant,
           (long)SendMessage(h, EM_GETLINECOUNT, 0, 0), calls, (unsigned long)error, text);
}

static void probe(const char *control, HWND h, int wide)
{
    size_t v, m;
    for (v = 0; v < NV; v++) {
        const char *ascii = variants[v].text;
        WCHAR wtext[64];
        size_t i, len = strlen(ascii);
        for (i = 0; i <= len; i++)
            wtext[i] = (unsigned char)ascii[i];
        clear_text(h, wide);
        if (wide)
            SendMessageW(h, WM_SETTEXT, 0, (LPARAM)wtext);
        else
            SendMessageA(h, WM_SETTEXT, 0, (LPARAM)ascii);
        report(control, "SETTEXT", "-", variants[v].name, h, wide, 0, 0);

        clear_text(h, wide);
        {
            SETTEXTEX st;
            st.flags = ST_DEFAULT;
            st.codepage = wide ? 1200 : CP_ACP;
            if (wide)
                SendMessageW(h, EM_SETTEXTEX, (WPARAM)&st, (LPARAM)wtext);
            else
                SendMessageA(h, EM_SETTEXTEX, (WPARAM)&st, (LPARAM)ascii);
            report(control, "SETTEXTEX", "-", variants[v].name, h, wide, 0, 0);
        }

        for (m = 0; m < NM; m++) {
            /* SF_TEXT with ANSI bytes, SF_TEXT|SF_UNICODE with UTF-16 bytes
               (wide control only), and SF_RTF with the same characters in
               an RTF document. */
            struct {
                const char *format;
                DWORD flags;
                const BYTE *data;
                LONG bytes;
            } streams[5];
            char rtf[128];
            BYTE bom[2 + 64 * sizeof(WCHAR)];
            int count = 0, s;

            snprintf(rtf, sizeof rtf, "{\\rtf1\\ansi %s}", ascii);
            streams[count].format = "SF_TEXT";
            streams[count].flags = SF_TEXT;
            streams[count].data = (const BYTE *)ascii;
            streams[count].bytes = (LONG)len;
            count++;
            if (wide) {
                streams[count].format = "SF_UNICODE";
                streams[count].flags = SF_TEXT | SF_UNICODE;
                streams[count].data = (const BYTE *)wtext;
                streams[count].bytes = (LONG)(len * sizeof(WCHAR));
                count++;
            }
            streams[count].format = "SF_RTF";
            streams[count].flags = SF_RTF;
            streams[count].data = (const BYTE *)rtf;
            streams[count].bytes = (LONG)strlen(rtf);
            count++;
            /* Plain text given as RTF (the way InfoAfterFile of a setup
               is streamed first: SF_RTF, and on failure SF_TEXT), and
               for the wide control a UTF-16 text with its byte-order
               mark. */
            streams[count].format = "SF_RTF/plain";
            streams[count].flags = SF_RTF;
            streams[count].data = (const BYTE *)ascii;
            streams[count].bytes = (LONG)len;
            count++;
            if (wide) {
                bom[0] = 0xFF;
                bom[1] = 0xFE;
                memcpy(bom + 2, wtext, len * sizeof(WCHAR));
                streams[count].format = "SF_RTF/bomW";
                streams[count].flags = SF_RTF;
                streams[count].data = bom;
                streams[count].bytes = (LONG)(2 + len * sizeof(WCHAR));
                count++;
            }

            for (s = 0; s < count; s++) {
                Feed feed_state;
                EDITSTREAM es;
                char label[64];
                LRESULT ok;
                feed_state.data = streams[s].data;
                feed_state.len = streams[s].bytes;
                feed_state.pos = 0;
                feed_state.calls = 0;
                feed_state.first = modes[m].first;
                feed_state.each = modes[m].each;
                es.dwCookie = (DWORD_PTR)&feed_state;
                es.dwError = 0;
                es.pfnCallback = feed;
                clear_text(h, wide);
                ok = SendMessage(h, EM_STREAMIN, streams[s].flags, (LPARAM)&es);
                snprintf(label, sizeof label, "%s/%s", streams[s].format, modes[m].name);
                report(control, "STREAMIN", label, variants[v].name, h, wide, feed_state.calls, es.dwError);
                (void)ok;
            }
        }
    }
}

int main(void)
{
    HMODULE riched20, msftedit;
    HWND parent, a, w;
    HINSTANCE self = GetModuleHandleW(NULL);

    riched20 = LoadLibraryA("riched20.dll");
    msftedit = LoadLibraryA("Msftedit.dll");
    printf("# riched2936: riched20 %s, Msftedit %s\n", riched20 ? "loaded" : "not loaded", msftedit ? "loaded" : "not loaded");
    parent = CreateWindowExA(0, "STATIC", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, self, NULL);
    a = CreateWindowExA(0, "RichEdit20A", "", WS_CHILD | ES_MULTILINE | ES_AUTOVSCROLL | WS_VSCROLL, 0, 0, 400, 300, parent, NULL, self, NULL);
    if (!a)
        printf("RichEdit20A: CreateWindowEx failed %lu\n", (unsigned long)GetLastError());
    else
        probe("RichEdit20A", a, 0);
    w = CreateWindowExW(0, MSFTEDIT_CLASS, L"", WS_CHILD | ES_MULTILINE | ES_AUTOVSCROLL | WS_VSCROLL, 0, 0, 400, 300, parent, NULL, self, NULL);
    if (!w)
        printf("RICHEDIT50W: CreateWindowEx failed %lu\n", (unsigned long)GetLastError());
    else
        probe("RICHEDIT50W", w, 1);
    return 0;
}
