/* AUDIO.EXE (64-bit): records a second from the line in with waveIn and
 * plays it back through DirectSound.
 *
 * 1. waveInOpen(WAVE_MAPPER, 48 kHz 16-bit stereo, CALLBACK_NULL), two
 *    half-second buffers, waveInStart, waiting (Sleep) until both are done.
 * 2. The second half second's pitch from its rising zero crossings, and
 *    its peak (a silent line in fails).
 * 3. DirectSoundCreate8, SetCooperativeLevel(DSSCL_PRIORITY), a one-second
 *    secondary buffer, Lock/copy/Unlock the recording into it, Play once
 *    and wait (GetStatus) until it has stopped by itself, its play cursor
 *    back at the start.
 *
 * It ends with the pitch it heard in Hz (e.g. 440) when every step
 * worked, else with the number of the step that failed (1..19): a VM
 * check feeds a tone into the line in and records the sound card's
 * output, which then holds the tone twice (the line in is not routed to
 * the output: only the DirectSound playback is heard). */
#include "win.h"

typedef struct {
    WORD wFormatTag, nChannels;
    DWORD nSamplesPerSec, nAvgBytesPerSec;
    WORD nBlockAlign, wBitsPerSample, cbSize;
} WAVEFORMATEX;

typedef struct WAVEHDR {
    char *lpData;
    DWORD dwBufferLength, dwBytesRecorded;
    UINT_PTR dwUser;
    DWORD dwFlags, dwLoops;
    struct WAVEHDR *lpNext;
    UINT_PTR reserved;
} WAVEHDR;

typedef void *HWAVEIN;
typedef long HRESULT;

#define WAVE_MAPPER ((UINT)-1)
#define WHDR_DONE 1
#define DSSCL_PRIORITY 2
#define DSBCAPS_CTRLVOLUME 0x80
#define DSBCAPS_GLOBALFOCUS 0x8000
#define DSBSTATUS_PLAYING 1

typedef struct {
    DWORD dwSize, dwFlags, dwBufferBytes, dwReserved;
    WAVEFORMATEX *lpwfxFormat;
    BYTE guid3DAlgorithm[16];
} DSBUFFERDESC;

/* The few vtable slots used (after IUnknown's three). */
typedef struct IDirectSoundBuffer IDirectSoundBuffer;
typedef struct {
    HRESULT(WINAPI *QueryInterface)(IDirectSoundBuffer *, const void *, void **);
    DWORD(WINAPI *AddRef)(IDirectSoundBuffer *);
    DWORD(WINAPI *Release)(IDirectSoundBuffer *);
    HRESULT(WINAPI *GetCaps)(IDirectSoundBuffer *, void *);
    HRESULT(WINAPI *GetCurrentPosition)(IDirectSoundBuffer *, DWORD *, DWORD *);
    HRESULT(WINAPI *GetFormat)(IDirectSoundBuffer *, WAVEFORMATEX *, DWORD, DWORD *);
    HRESULT(WINAPI *GetVolume)(IDirectSoundBuffer *, LONG *);
    HRESULT(WINAPI *GetPan)(IDirectSoundBuffer *, LONG *);
    HRESULT(WINAPI *GetFrequency)(IDirectSoundBuffer *, DWORD *);
    HRESULT(WINAPI *GetStatus)(IDirectSoundBuffer *, DWORD *);
    HRESULT(WINAPI *Initialize)(IDirectSoundBuffer *, void *, const DSBUFFERDESC *);
    HRESULT(WINAPI *Lock)(IDirectSoundBuffer *, DWORD, DWORD, void **, DWORD *, void **, DWORD *, DWORD);
    HRESULT(WINAPI *Play)(IDirectSoundBuffer *, DWORD, DWORD, DWORD);
    HRESULT(WINAPI *SetCurrentPosition)(IDirectSoundBuffer *, DWORD);
    HRESULT(WINAPI *SetFormat)(IDirectSoundBuffer *, const WAVEFORMATEX *);
    HRESULT(WINAPI *SetVolume)(IDirectSoundBuffer *, LONG);
    HRESULT(WINAPI *SetPan)(IDirectSoundBuffer *, LONG);
    HRESULT(WINAPI *SetFrequency)(IDirectSoundBuffer *, DWORD);
    HRESULT(WINAPI *Stop)(IDirectSoundBuffer *);
    HRESULT(WINAPI *Unlock)(IDirectSoundBuffer *, void *, DWORD, void *, DWORD);
} IDirectSoundBufferVtbl;
struct IDirectSoundBuffer {
    const IDirectSoundBufferVtbl *v;
};

typedef struct IDirectSound IDirectSound;
typedef struct {
    HRESULT(WINAPI *QueryInterface)(IDirectSound *, const void *, void **);
    DWORD(WINAPI *AddRef)(IDirectSound *);
    DWORD(WINAPI *Release)(IDirectSound *);
    HRESULT(WINAPI *CreateSoundBuffer)(IDirectSound *, const DSBUFFERDESC *, IDirectSoundBuffer **, void *);
    HRESULT(WINAPI *GetCaps)(IDirectSound *, void *);
    HRESULT(WINAPI *DuplicateSoundBuffer)(IDirectSound *, IDirectSoundBuffer *, IDirectSoundBuffer **);
    HRESULT(WINAPI *SetCooperativeLevel)(IDirectSound *, HWND, DWORD);
} IDirectSoundVtbl;
struct IDirectSound {
    const IDirectSoundVtbl *v;
};

IMPORT UINT WINAPI waveInOpen(HWAVEIN *, UINT, const WAVEFORMATEX *, UINT_PTR, UINT_PTR, DWORD);
IMPORT UINT WINAPI waveInPrepareHeader(HWAVEIN, WAVEHDR *, UINT);
IMPORT UINT WINAPI waveInUnprepareHeader(HWAVEIN, WAVEHDR *, UINT);
IMPORT UINT WINAPI waveInAddBuffer(HWAVEIN, WAVEHDR *, UINT);
IMPORT UINT WINAPI waveInStart(HWAVEIN);
IMPORT UINT WINAPI waveInClose(HWAVEIN);
IMPORT HRESULT WINAPI DirectSoundCreate8(const void *, IDirectSound **, void *);
IMPORT void WINAPI Sleep(DWORD);
IMPORT HWND WINAPI GetDesktopWindow(void);

void *memset(void *d, int c, UINT_PTR n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}

void *memcpy(void *d, const void *s, UINT_PTR n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

#define RATE 48000
#define HALF (RATE / 2)
/* A second of stereo 16-bit frames. */
static short recording[RATE * 2];

void start(void) {
    WAVEFORMATEX format = {1, 2, RATE, RATE * 4, 4, 16, 0};
    HWAVEIN in;
    if (waveInOpen(&in, WAVE_MAPPER, &format, 0, 0, 0)) ExitProcess(1);
    WAVEHDR headers[2];
    memset(headers, 0, sizeof headers);
    for (int i = 0; i < 2; i++) {
        headers[i].lpData = (char *)(recording + i * HALF * 2);
        headers[i].dwBufferLength = HALF * 4;
        if (waveInPrepareHeader(in, &headers[i], sizeof headers[i])) ExitProcess(2);
        if (waveInAddBuffer(in, &headers[i], sizeof headers[i])) ExitProcess(3);
    }
    if (waveInStart(in)) ExitProcess(4);
    for (int waited = 0; !(headers[1].dwFlags & WHDR_DONE); waited += 10) {
        if (waited > 5000) ExitProcess(5);
        Sleep(10);
    }
    if (!(headers[0].dwFlags & WHDR_DONE) || headers[1].dwBytesRecorded != HALF * 4) ExitProcess(6);
    for (int i = 0; i < 2; i++) waveInUnprepareHeader(in, &headers[i], sizeof headers[i]);
    if (waveInClose(in)) ExitProcess(7);

    /* The second half second: its peak and pitch (rising crossings of
     * the left channel, twice of them a second). */
    const short *half = recording + HALF * 2;
    int peak = 0, rising = 0;
    for (int i = 0; i < HALF; i++) {
        int s = half[i * 2];
        if (s > peak) peak = s;
        if (-s > peak) peak = -s;
        if (i > 0 && half[(i - 1) * 2] < 0 && s >= 0) rising++;
    }
    if (peak < 1000) ExitProcess(8);
    int hertz = rising * 2;

    IDirectSound *ds;
    if (DirectSoundCreate8(0, &ds, 0) < 0) ExitProcess(10);
    if (ds->v->SetCooperativeLevel(ds, GetDesktopWindow(), DSSCL_PRIORITY) < 0) ExitProcess(11);
    DSBUFFERDESC desc;
    memset(&desc, 0, sizeof desc);
    desc.dwSize = sizeof desc;
    desc.dwFlags = DSBCAPS_CTRLVOLUME | DSBCAPS_GLOBALFOCUS;
    desc.dwBufferBytes = sizeof recording;
    desc.lpwfxFormat = &format;
    IDirectSoundBuffer *buffer;
    if (ds->v->CreateSoundBuffer(ds, &desc, &buffer, 0) < 0) ExitProcess(12);
    void *first, *second;
    DWORD first_bytes, second_bytes;
    if (buffer->v->Lock(buffer, 0, sizeof recording, &first, &first_bytes, &second, &second_bytes, 0) < 0) ExitProcess(13);
    if (first_bytes != sizeof recording || second_bytes != 0) ExitProcess(13);
    memcpy(first, recording, first_bytes);
    if (buffer->v->Unlock(buffer, first, first_bytes, second, second_bytes) < 0) ExitProcess(14);
    if (buffer->v->Play(buffer, 0, 0, 0) < 0) ExitProcess(15);
    DWORD status = DSBSTATUS_PLAYING;
    for (int waited = 0; status & DSBSTATUS_PLAYING; waited += 10) {
        if (waited > 4000) ExitProcess(16);
        Sleep(10);
        if (buffer->v->GetStatus(buffer, &status) < 0) ExitProcess(16);
    }
    DWORD play, write;
    if (buffer->v->GetCurrentPosition(buffer, &play, &write) < 0 || play != 0) ExitProcess(17);
    buffer->v->Release(buffer);
    ds->v->Release(ds);
    ExitProcess(hertz);
}
