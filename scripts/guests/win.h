/* The little of the Windows headers OTW's test programs use (no SDK
 * needed: built with clang for *-pc-windows-msvc, without a C library). */
#pragma once

typedef unsigned char BYTE;
typedef unsigned short WORD;
typedef unsigned int DWORD, UINT;
typedef int BOOL, LONG;
typedef float FLOAT;
#ifdef _WIN64
typedef unsigned long long UINT_PTR, WPARAM;
typedef long long LONG_PTR, LPARAM, LRESULT;
#else
typedef unsigned int UINT_PTR, WPARAM;
typedef int LONG_PTR, LPARAM, LRESULT;
#endif
typedef void *HANDLE, *HWND, *HDC, *HINSTANCE, *HMODULE, *HGLRC, *HICON, *HCURSOR, *HBRUSH, *HMENU;
typedef const char *LPCSTR;

#define WINAPI __stdcall
#define IMPORT __declspec(dllimport)

typedef LRESULT(WINAPI *WNDPROC)(HWND, UINT, WPARAM, LPARAM);

typedef struct {
    UINT style;
    WNDPROC lpfnWndProc;
    int cbClsExtra, cbWndExtra;
    HINSTANCE hInstance;
    HICON hIcon;
    HCURSOR hCursor;
    HBRUSH hbrBackground;
    LPCSTR lpszMenuName, lpszClassName;
} WNDCLASSA;

typedef struct { LONG x, y; } POINT;
typedef struct { LONG left, top, right, bottom; } RECT;
typedef struct {
    HWND hwnd;
    UINT message;
    WPARAM wParam;
    LPARAM lParam;
    DWORD time;
    POINT pt;
} MSG;

typedef struct {
    WORD nSize, nVersion;
    DWORD dwFlags;
    BYTE iPixelType, cColorBits, cRedBits, cRedShift, cGreenBits, cGreenShift, cBlueBits, cBlueShift, cAlphaBits,
        cAlphaShift, cAccumBits, cAccumRedBits, cAccumGreenBits, cAccumBlueBits, cAccumAlphaBits, cDepthBits,
        cStencilBits, cAuxBuffers, iLayerType, bReserved;
    DWORD dwLayerMask, dwVisibleMask, dwDamageMask;
} PIXELFORMATDESCRIPTOR;

#define WS_OVERLAPPEDWINDOW 0x00CF0000
#define WS_VISIBLE 0x10000000
#define WM_DESTROY 0x0002
#define WM_PAINT 0x000F
#define WM_CLOSE 0x0010
#define PFD_DOUBLEBUFFER 1
#define PFD_DRAW_TO_WINDOW 4
#define PFD_SUPPORT_OPENGL 0x20

IMPORT HMODULE WINAPI GetModuleHandleA(LPCSTR);
IMPORT void WINAPI ExitProcess(UINT);
IMPORT HMODULE WINAPI LoadLibraryA(LPCSTR);
IMPORT void *WINAPI GetProcAddress(HMODULE, LPCSTR);
IMPORT WORD WINAPI RegisterClassA(const WNDCLASSA *);
IMPORT HWND WINAPI CreateWindowExA(DWORD, LPCSTR, LPCSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, void *);
IMPORT BOOL WINAPI GetMessageA(MSG *, HWND, UINT, UINT);
IMPORT BOOL WINAPI TranslateMessage(const MSG *);
IMPORT LRESULT WINAPI DispatchMessageA(const MSG *);
IMPORT LRESULT WINAPI DefWindowProcA(HWND, UINT, WPARAM, LPARAM);
IMPORT void WINAPI PostQuitMessage(int);
IMPORT HDC WINAPI GetDC(HWND);
IMPORT BOOL WINAPI GetClientRect(HWND, RECT *);
IMPORT BOOL WINAPI ValidateRect(HWND, const RECT *);
IMPORT int WINAPI ChoosePixelFormat(HDC, const PIXELFORMATDESCRIPTOR *);
IMPORT BOOL WINAPI SetPixelFormat(HDC, int, const PIXELFORMATDESCRIPTOR *);
IMPORT BOOL WINAPI SwapBuffers(HDC);

/* clang emits calls to these for struct copies and zeroing. */
void *memset(void *d, int c, UINT_PTR n);
void *memcpy(void *d, const void *s, UINT_PTR n);
