/* CreateDIBSection on a file mapping (hSection, dwOffset), measured for
 * #1367.
 *
 * One line per case: the mapping (paging file, PAGE_READWRITE unless the
 * case says otherwise, 128 KiB), the DIB (16x16, 32 bpp: 1024 bytes,
 * unless said), the offset; then
 *
 *   ret ok|null err N; bits%64K 0xN; base delta 0xN (bits minus
 *   VirtualQuery's AllocationBase); type 0xN protect 0xN region 0xN;
 *   dsh same|0xN; dsOffset 0xN; view->bits same|diff; bits->view
 *   same|diff; gdi->view same|diff; after delete: state 0xN, map again
 *   ok|err N
 *
 * GetLastError is set to 0 before each call.
 *
 * cl /nologo /W3 dib1367.c gdi32.lib user32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HBITMAP make(HANDLE section, DWORD offset, int w, int h, void **bits)
{
    BITMAPINFO bmi;
    memset(&bmi, 0, sizeof bmi);
    bmi.bmiHeader.biSize = sizeof bmi.bmiHeader;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    *bits = NULL;
    SetLastError(0);
    return CreateDIBSection(NULL, &bmi, DIB_RGB_COLORS, bits, section, offset);
}

static void probe(const char *label, HANDLE mapping, DWORD offset, int w, int h, int full)
{
    void *bits;
    HBITMAP bm = make(mapping, offset, w, h, &bits);
    DWORD err = GetLastError();
    printf("%s: ret %s err %lu", label, bm ? "ok" : "null", err);
    if (!bm) {
        printf("; bits %s\n", bits ? "set" : "null");
        return;
    }
    MEMORY_BASIC_INFORMATION mbi;
    VirtualQuery(bits, &mbi, sizeof mbi);
    printf("; bits%%64K 0x%lx; base delta 0x%lx; type 0x%lx protect 0x%lx region 0x%lx",
           (unsigned long)((ULONG_PTR)bits & 0xFFFF),
           (unsigned long)((char *)bits - (char *)mbi.AllocationBase),
           mbi.Type, mbi.Protect, (unsigned long)mbi.RegionSize);
    DIBSECTION ds;
    memset(&ds, 0, sizeof ds);
    GetObject(bm, sizeof ds, &ds);
    if (ds.dshSection == mapping)
        printf("; dsh same");
    else
        printf("; dsh 0x%p", ds.dshSection);
    printf("; dsOffset 0x%lx", ds.dsOffset);
    if (full && mapping) {
        unsigned char *view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, 0);
        if (view) {
            unsigned char *at = view + offset;
            at[0] = 0x5A; at[1] = 0xA5;
            printf("; view->bits %s", ((unsigned char *)bits)[0] == 0x5A && ((unsigned char *)bits)[1] == 0xA5 ? "same" : "diff");
            ((unsigned char *)bits)[4] = 0x33;
            printf("; bits->view %s", at[4] == 0x33 ? "same" : "diff");
            HDC dc = CreateCompatibleDC(NULL);
            HGDIOBJ old = SelectObject(dc, bm);
            SetPixel(dc, 2, 0, RGB(0x11, 0x22, 0x33));
            GdiFlush();
            printf("; gdi->view %s", at[8] == 0x33 && at[9] == 0x22 && at[10] == 0x11 ? "same" : "diff");
            /* Deleted while selected: is the view still there? */
            DeleteObject(bm);
            VirtualQuery(bits, &mbi, sizeof mbi);
            printf("; deleted selected: state 0x%lx", mbi.State);
            SelectObject(dc, old);
            VirtualQuery(bits, &mbi, sizeof mbi);
            printf("; deselected: state 0x%lx", mbi.State);
            DeleteDC(dc);
            UnmapViewOfFile(view);
            bm = NULL;
        } else {
            printf("; view err %lu", GetLastError());
        }
    }
    if (bm) {
        DeleteObject(bm);
        VirtualQuery(bits, &mbi, sizeof mbi);
        printf("; after delete: state 0x%lx", mbi.State);
    }
    if (mapping) {
        SetLastError(0);
        void *again = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        if (again) {
            printf(", map again ok");
            UnmapViewOfFile(again);
        } else {
            printf(", map again err %lu", GetLastError());
        }
    }
    printf("\n");
}

int main(void)
{
    HANDLE rw = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x20000, NULL);
    probe("rw off 0", rw, 0, 16, 16, 1);
    probe("rw off 4", rw, 4, 16, 16, 1);
    probe("rw off 0x1000", rw, 0x1000, 16, 16, 1);
    probe("rw off 0x10004", rw, 0x10004, 16, 16, 1);
    probe("rw off 2", rw, 2, 16, 16, 0);
    probe("rw off 1", rw, 1, 16, 16, 0);
    probe("rw off 0x1fc00 (fits)", rw, 0x1FC00, 16, 16, 1);
    probe("rw off 0x1fe00 (crosses end)", rw, 0x1FE00, 16, 16, 0);
    probe("rw off 0x20000 (at end)", rw, 0x20000, 16, 16, 0);
    probe("rw off 0x30000 (past)", rw, 0x30000, 16, 16, 0);
    probe("rw 256x256 (bigger than mapping)", rw, 0, 256, 256, 0);
    probe("rw 128x256 (exactly mapping)", rw, 0, 128, 256, 0);
    probe("null section off 5", NULL, 5, 16, 16, 0);
    probe("bad handle 0x1234", (HANDLE)0x1234, 0, 16, 16, 0);
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    probe("event handle", event, 0, 16, 16, 0);
    CloseHandle(event);

    HANDLE ro = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READONLY, 0, 0x20000, NULL);
    probe("readonly mapping", ro, 0, 16, 16, 0);
    HANDLE wc = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_WRITECOPY, 0, 0x20000, NULL);
    probe("writecopy mapping", wc, 0, 16, 16, 0);
    HANDLE xrw = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_EXECUTE_READWRITE, 0, 0x20000, NULL);
    probe("execute-readwrite mapping", xrw, 0, 16, 16, 0);
    HANDLE readonly_handle = NULL;
    DuplicateHandle(GetCurrentProcess(), rw, GetCurrentProcess(), &readonly_handle, FILE_MAP_READ, FALSE, 0);
    probe("rw mapping, FILE_MAP_READ handle", readonly_handle, 0, 16, 16, 0);
    HANDLE write_handle = NULL;
    DuplicateHandle(GetCurrentProcess(), rw, GetCurrentProcess(), &write_handle, FILE_MAP_WRITE, FALSE, 0);
    probe("rw mapping, FILE_MAP_WRITE handle", write_handle, 0, 16, 16, 0);

    /* A file's mapping: the picture reaches the file. */
    char path[MAX_PATH], dir[MAX_PATH];
    GetTempPathA(MAX_PATH, dir);
    GetTempFileNameA(dir, "dib", 0, path);
    HANDLE file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    HANDLE fmap = CreateFileMappingW(file, NULL, PAGE_READWRITE, 0, 0x2000, NULL);
    void *bits;
    HBITMAP bm = make(fmap, 0x1000, 16, 16, &bits);
    printf("file mapping: ret %s err %lu", bm ? "ok" : "null", GetLastError());
    if (bm) {
        ((unsigned char *)bits)[0] = 0x77;
        DeleteObject(bm);
    }
    CloseHandle(fmap);
    unsigned char byte = 0;
    DWORD got = 0;
    SetFilePointer(file, 0x1000, NULL, FILE_BEGIN);
    ReadFile(file, &byte, 1, &got, NULL);
    printf("; file byte at 0x1000 0x%02x\n", byte);
    CloseHandle(file);
    DeleteFileA(path);

    /* Many rounds: views left behind? */
    int failed = 0;
    for (int i = 0; i < 2000; i++) {
        bm = make(rw, 0x1000, 16, 16, &bits);
        if (!bm) { failed++; continue; }
        DeleteObject(bm);
    }
    printf("2000 rounds: failed %d\n", failed);
    return 0;
}
