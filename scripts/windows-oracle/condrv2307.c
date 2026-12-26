/* The console driver's device as a console's host sees it (#2307): this
 * program opens \Device\ConDrv\Server and \Reference under it, starts
 * itself as a program in that console (PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
 * naming a record of three handles, the reference second, as conpty.dll
 * keeps), and serves it: each request it reads, what came with it, and
 * what the driver says to requests that are wrong.
 * The packets' layouts are the driver's interface, documented in the
 * published Windows Terminal source (dep/Console/condrv.h, conmsgl1.h,
 * conmsgl2.h); these are this probe's own declarations of them.
 * cl /nologo /W3 condrv2307.c ntdll.lib advapi32.lib
 * condrv2307.exe              the host: prints what it is asked
 * condrv2307.exe child FILE   the program in the console: its calls' results into FILE */
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A000006
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE RootDirectory; USTR *ObjectName; ULONG Attributes; PVOID SecurityDescriptor; PVOID SecurityQualityOfService; } OBJ_ATTR;
typedef struct { union { LONG Status; PVOID Pointer; } u; ULONG_PTR Information; } IOSB;
__declspec(dllimport) LONG NTAPI NtOpenFile(HANDLE *, ACCESS_MASK, OBJ_ATTR *, IOSB *, ULONG, ULONG);
__declspec(dllimport) LONG NTAPI NtQueryVolumeInformationFile(HANDLE, IOSB *, PVOID, ULONG, ULONG);
__declspec(dllimport) LONG NTAPI NtDeviceIoControlFile(HANDLE, HANDLE, PVOID, PVOID, IOSB *, ULONG, PVOID, ULONG, PVOID, ULONG);

typedef struct { LUID id; ULONG_PTR process, object; ULONG function, input, output, reserved; } DESC;
typedef struct { PVOID data; ULONG size, offset; } PIECE;
typedef struct { LUID id; IOSB io; PIECE write; } COMPLETE;
typedef struct { LUID id; PIECE buffer; } OPERATION;
typedef struct { DESC d; BYTE rest[2048]; } MESSAGE;

#define CODE(function, method) (0x50u << 16 | (function) << 2 | (method))
#define READ_IO CODE(1, 2)
#define COMPLETE_IO CODE(2, 3)
#define READ_INPUT CODE(3, 3)
#define WRITE_OUTPUT CODE(4, 3)
#define ISSUE_USER_IO CODE(5, 2)
#define SET_SERVER_INFORMATION CODE(7, 3)
#define GET_SERVER_PID CODE(8, 3)
#define ALLOW_VIA_UIACCESS CODE(12, 3)

static LONG open_at(HANDLE *out, HANDLE root, const wchar_t *name, ACCESS_MASK access, ULONG attributes, ULONG options)
{
    USTR text;
    OBJ_ATTR oa;
    IOSB io;
    text.Buffer = (PWSTR)name;
    text.Length = (USHORT)(wcslen(name) * 2);
    text.MaximumLength = text.Length;
    memset(&oa, 0, sizeof oa);
    oa.Length = sizeof oa;
    oa.RootDirectory = root;
    oa.ObjectName = &text;
    oa.Attributes = attributes;
    *out = NULL;
    return NtOpenFile(out, access, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, options);
}

/* How long a request may wait (milliseconds). */
static DWORD patience = 20000;

static LONG control(HANDLE h, ULONG code, void *in, ULONG in_len, void *out, ULONG out_len, ULONG_PTR *information)
{
    IOSB io;
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    LONG status;
    memset(&io, 0, sizeof io);
    status = NtDeviceIoControlFile(h, event, NULL, NULL, &io, code, in, in_len, out, out_len);
    if (status == 0x103) {
        /* (One that never ends is cancelled: 00000102 here.) */
        if (WaitForSingleObject(event, patience) == WAIT_TIMEOUT) {
            CancelIoEx(h, NULL);
            WaitForSingleObject(event, INFINITE);
            status = 0x102;
        } else {
            status = io.u.Status;
        }
    }
    if (information) *information = io.Information;
    CloseHandle(event);
    return status;
}

static void hex(const char *label, const BYTE *bytes, ULONG len)
{
    ULONG i;
    printf("%s", label);
    for (i = 0; i < len; i++) printf("%s%02x", i ? " " : "", bytes[i]);
    printf("\n");
}

static HANDLE server;

static LONG read_input(LUID id, ULONG offset, void *to, ULONG size)
{
    OPERATION op;
    op.id = id;
    op.buffer.data = to;
    op.buffer.size = size;
    op.buffer.offset = offset;
    return control(server, READ_INPUT, &op, sizeof op, NULL, 0, NULL);
}

static LONG write_output(LUID id, ULONG offset, void *from, ULONG size)
{
    OPERATION op;
    op.id = id;
    op.buffer.data = from;
    op.buffer.size = size;
    op.buffer.offset = offset;
    return control(server, WRITE_OUTPUT, &op, sizeof op, NULL, 0, NULL);
}

static LONG complete(LUID id, LONG status, ULONG_PTR information, void *data, ULONG size)
{
    COMPLETE c;
    memset(&c, 0, sizeof c);
    c.id = id;
    c.io.u.Status = status;
    c.io.Information = information;
    c.write.data = data;
    c.write.size = size;
    return control(server, COMPLETE_IO, &c, sizeof c, NULL, 0, NULL);
}

static DWORD WINAPI watchdog(void *unused)
{
    (void)unused;
    Sleep(60000);
    printf("watchdog: the host waited a minute\n");
    fflush(stdout);
    ExitProcess(3);
}

static DWORD WINAPI read_after(void *unused)
{
    MESSAGE m;
    ULONG_PTR information = 0;
    LONG status;
    (void)unused;
    patience = 3000;
    status = control(server, READ_IO, NULL, 0, &m.d, sizeof m, &information);
    printf("READ_IO after the disconnect: status %08lx information %lu\n", status, (ULONG)information);
    fflush(stdout);
    return 0;
}

/* What the driver says to requests that are wrong, with request `id`
 * read and not yet answered (its input `input` bytes, its output
 * `output`). */
static void wrong(LUID id, ULONG input, ULONG output, HANDLE reference)
{
    LUID other = id;
    BYTE bytes[64];
    ULONG_PTR information = 0;
    other.LowPart += 1000;
    memset(bytes, 0, sizeof bytes);
    printf("READ_INPUT of another identifier: %08lx\n", read_input(other, 0, bytes, 4));
    printf("READ_INPUT past the input: %08lx\n", read_input(id, input, bytes, 4));
    printf("READ_INPUT of the last bytes and more: %08lx\n", read_input(id, input - 2, bytes, 4));
    printf("READ_INPUT of nothing: %08lx\n", read_input(id, 0, bytes, 0));
    printf("WRITE_OUTPUT of another identifier: %08lx\n", write_output(other, 0, bytes, 4));
    printf("WRITE_OUTPUT past the output: %08lx\n", write_output(id, output, bytes, 4));
    printf("WRITE_OUTPUT of the last bytes and more: %08lx\n", write_output(id, output - 2, bytes, 4));
    printf("COMPLETE_IO of another identifier: %08lx\n", complete(other, 0, 0, NULL, 0));
    printf("COMPLETE_IO too short: %08lx\n", control(server, COMPLETE_IO, bytes, 8, NULL, 0, NULL));
    printf("READ_INPUT too short: %08lx\n", control(server, READ_INPUT, bytes, 8, NULL, 0, NULL));
    printf("an unknown request: %08lx\n", control(server, CODE(40, 3), NULL, 0, NULL, 0, NULL));
    printf("GET_SERVER_PID of the server: %08lx information %lu\n", control(server, GET_SERVER_PID, NULL, 0, bytes, 4, &information), (ULONG)information);
    printf("READ_INPUT of the reference: %08lx\n", control(reference, READ_INPUT, bytes, sizeof(OPERATION), NULL, 0, NULL));
    printf("ALLOW_VIA_UIACCESS of the reference: %08lx\n", control(reference, ALLOW_VIA_UIACCESS, NULL, 0, NULL, 0, NULL));
}

static int host(const wchar_t *self)
{
    HANDLE reference, second, event, pipe_read, pipe_write;
    HANDLE record[3];
    STARTUPINFOEXW si;
    PROCESS_INFORMATION pi;
    SIZE_T size = 0;
    wchar_t line[1024];
    MESSAGE m;
    COMPLETE reply;
    BOOL have_reply = FALSE, over = FALSE;
    BYTE body[512];
    int requests = 0;
    LONG status;

    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    status = open_at(&server, NULL, L"\\Device\\ConDrv\\Server", GENERIC_ALL, 0, 0);
    printf("open \\Device\\ConDrv\\Server: %08lx file type %lu\n", status, GetFileType(server));
    status = open_at(&reference, server, L"\\Reference", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
    printf("open \\Reference under the server: %08lx file type %lu\n", status, GetFileType(reference));
    {
        /* FileFsDeviceInformation (class 4): what OpenConsole.exe asks of
           the server handle it is given before it serves it. */
        ULONG device[2] = { 0xcccccccc, 0xcccccccc };
        IOSB io = { 0 };
        status = NtQueryVolumeInformationFile(server, &io, device, sizeof device, 4);
        printf("the server's device: %08lx type 0x%lx characteristics 0x%lx\n", status, device[0], device[1]);
        device[0] = device[1] = 0xcccccccc;
        status = NtQueryVolumeInformationFile(reference, &io, device, sizeof device, 4);
        printf("the reference's device: %08lx type 0x%lx characteristics 0x%lx\n", status, device[0], device[1]);
    }
    status = open_at(&second, reference, L"\\Reference", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
    printf("open \\Reference under the reference: %08lx\n", status);
    if (second) CloseHandle(second);
    status = open_at(&second, NULL, L"\\Reference", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
    printf("open \\Reference under nothing: %08lx\n", status);
    status = open_at(&second, server, L"\\Other", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
    printf("open \\Other under the server: %08lx\n", status);
    status = open_at(&second, NULL, L"\\Device\\ConDrv\\Other", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
    printf("open \\Device\\ConDrv\\Other: %08lx\n", status);
    status = open_at(&second, NULL, L"\\Device\\ConDrv", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
    printf("open \\Device\\ConDrv: %08lx\n", status);
    if (second) CloseHandle(second);

    event = CreateEventW(NULL, TRUE, FALSE, NULL);
    printf("SET_SERVER_INFORMATION: %08lx\n", control(server, SET_SERVER_INFORMATION, &event, sizeof event, NULL, 0, NULL));
    printf("SET_SERVER_INFORMATION again: %08lx\n", control(server, SET_SERVER_INFORMATION, &event, sizeof event, NULL, 0, NULL));
    printf("ALLOW_VIA_UIACCESS: %08lx\n", control(server, ALLOW_VIA_UIACCESS, NULL, 0, NULL, 0, NULL));
    patience = 2000;
    printf("READ_IO with room for 8 bytes and no request: %08lx\n", control(server, READ_IO, NULL, 0, &m.d, 8, NULL));
    patience = 20000;

    CreatePipe(&pipe_read, &pipe_write, NULL, 0);
    record[0] = pipe_write;
    record[1] = reference;
    DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &record[2], 0, FALSE, DUPLICATE_SAME_ACCESS);
    memset(&si, 0, sizeof si);
    si.StartupInfo.cb = sizeof si;
    InitializeProcThreadAttributeList(NULL, 1, 0, &size);
    si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)HeapAlloc(GetProcessHeap(), 0, size);
    InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &size);
    if (!UpdateProcThreadAttribute(si.lpAttributeList, 0, 0x00020016, record, sizeof(HANDLE), NULL, NULL))
        printf("UpdateProcThreadAttribute failed: %lu\n", GetLastError());
    swprintf(line, 1024, L"\"%s\" child condrv2307-child.txt", self);
    /* (No standard handles of its own: the console's, as node-pty starts
     * a shell. With no token: as conpty.dll starts its host.) */
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    if (!CreateProcessAsUserW(NULL, NULL, line, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &si.StartupInfo, &pi)) {
        printf("CreateProcessAsUser with no token failed: %lu\n", GetLastError());
        return 1;
    }
    printf("CreateProcessAsUser with no token: 1\n");
    printf("the program started\n");
    fflush(stdout);

    while (!over && requests < 200) {
        ULONG_PTR information = 0;
        ULONG after;
        memset(&m, 0, sizeof m);
        status = control(server, READ_IO, have_reply ? &reply : NULL, have_reply ? sizeof reply : 0, &m.d, sizeof m, &information);
        have_reply = FALSE;
        if (status) {
            printf("READ_IO: %08lx\n", status);
            break;
        }
        requests++;
        after = (ULONG)information - sizeof(DESC);
        printf("request %d: function %lu input %lu output %lu information %lu (the descriptor and %lu)", requests, m.d.function, m.d.input, m.d.output, (ULONG)information, after);
        if (m.d.function == 1)
            printf(" process %s object %s\n", m.d.process == pi.dwProcessId ? "the program's id" : "other", m.d.object == pi.dwThreadId ? "its thread's id" : "other");
        else
            printf(" process %#Ix object %#Ix\n", m.d.process, m.d.object);
        memset(&reply, 0, sizeof reply);
        reply.id = m.d.id;
        switch (m.d.function) {
        case 1: {
            /* The program connects: what it tells of itself. */
            static BYTE told[2048];
            ULONG_PTR names[3] = { 0x1110, 0x2220, 0x3330 };
            hex("  after the descriptor: ", m.rest, after > 48 ? 48 : after);
            printf("  READ_INPUT of what it tells: %08lx\n", read_input(m.d.id, 0, told, m.d.input > sizeof told ? sizeof told : m.d.input));
            hex("  its first 36 bytes: ", told, 36);
            printf("  title length %u, application length %u \"%ls\", folder length %u\n", *(USHORT *)(told + 34), *(USHORT *)(told + 558), (wchar_t *)(told + 560), *(USHORT *)(told + 816));
            printf("  title is the program's path: %d, group is %s\n", !_wcsicmp((wchar_t *)(told + 36), self), *(ULONG *)(told + 28) == pi.dwProcessId ? "the program's id" : *(ULONG *)(told + 28) == GetCurrentProcessId() ? "the host's id" : "another");
            wrong(m.d.id, m.d.input, m.d.output, reference);
            printf("  COMPLETE_IO: %08lx\n", complete(m.d.id, 0, sizeof names, names, sizeof names));
            printf("  COMPLETE_IO again: %08lx\n", complete(m.d.id, 0, sizeof names, names, sizeof names));
            break;
        }
        case 2:
            printf("  the program disconnects\n");
            printf("  COMPLETE_IO: %08lx\n", complete(m.d.id, 0, 0, NULL, 0));
            over = TRUE;
            break;
        case 3:
            hex("  the object to make: ", m.rest, after > 16 ? 16 : after);
            reply.io.Information = 0x4440 + requests * 16;
            have_reply = TRUE;
            break;
        case 5: {
            BYTE text[256];
            ULONG n = m.d.input > sizeof text ? sizeof text : m.d.input;
            hex("  after the descriptor: ", m.rest, after > 16 ? 16 : after);
            printf("  READ_INPUT: %08lx\n", read_input(m.d.id, 0, text, n));
            hex("  written: ", text, n);
            reply.io.Information = m.d.input;
            have_reply = TRUE;
            break;
        }
        case 6:
            printf("  WRITE_OUTPUT: %08lx\n", write_output(m.d.id, 0, "ab\r\n", 4));
            reply.io.Information = 4;
            have_reply = TRUE;
            break;
        case 7: {
            ULONG api = *(ULONG *)m.rest, body_size = *(ULONG *)(m.rest + 4);
            ULONG room = body_size > sizeof body ? sizeof body : body_size;
            printf("  api %08lx body %lu\n", api, body_size);
            hex("  body: ", m.rest + 8, room > 40 ? 40 : room);
            memcpy(body, m.rest + 8, room);
            if (api == 0x01000000) {
                *(ULONG *)body = 437;
            } else if (api == 0x01000001) {
                *(ULONG *)body = m.d.object == 0x2220 ? 0x1f7 : 7;
            } else if (api == 0x01000004) {
                BYTE key[20];
                memset(key, 0, sizeof key);
                key[0] = 1; key[4] = 1; key[8] = 1; key[10] = 'X'; key[12] = 0x2d; key[14] = 'x';
                printf("  WRITE_OUTPUT of a record: %08lx\n", write_output(m.d.id, body_size, key, sizeof key));
                *(ULONG *)body = 1;
                reply.io.Information = sizeof key;
            } else if (api == 0x01000006) {
                BYTE text[256];
                ULONG n = m.d.input - 8 - body_size;
                if (n > sizeof text) n = sizeof text;
                printf("  READ_INPUT after the message: %08lx\n", read_input(m.d.id, 8 + body_size, text, n));
                hex("  written: ", text, n);
                *(ULONG *)body = n;
            } else if (api == 0x02000007) {
                SHORT *info = (SHORT *)body;
                info[0] = 80; info[1] = 25; info[6] = 7; info[7] = 79; info[8] = 24; info[9] = 80; info[10] = 25;
            }
            reply.write.data = body;
            reply.write.size = room;
            have_reply = TRUE;
            break;
        }
        default:
            hex("  after the descriptor: ", m.rest, after > 16 ? 16 : after);
            have_reply = TRUE;
            break;
        }
        fflush(stdout);
    }
    if (over) {
        HANDLE thread = CreateThread(NULL, 0, read_after, NULL, 0, NULL);
        WaitForSingleObject(thread, 10000);
    }
    printf("the program: wait %lu", WaitForSingleObject(pi.hProcess, 5000));
    {
        DWORD code = 0;
        GetExitCodeProcess(pi.hProcess, &code);
        printf(" exit code %lu\n", code);
    }
    {
        /* The program gone and no reference left (node-pty lets conpty.dll's
           go once its program runs): what ends a host. */
        MESSAGE m;
        ULONG_PTR information = 0;
        CloseHandle(reference);
        patience = 3000;
        status = control(server, READ_IO, NULL, 0, &m.d, sizeof m, &information);
        printf("READ_IO with the program gone and no reference: status %08lx information %lu\n", status, (ULONG)information);
        status = control(server, READ_IO, NULL, 0, &m.d, sizeof m, &information);
        printf("READ_IO again: status %08lx information %lu\n", status, (ULONG)information);
        status = open_at(&second, server, L"\\Reference", GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, 0, 0x20);
        printf("open \\Reference under the server then: %08lx\n", status);
    }
    {
        FILE *f = fopen("condrv2307-child.txt", "r");
        char text[512];
        printf("== the program's own words\n");
        while (f && fgets(text, sizeof text, f)) fputs(text, stdout);
        if (f) fclose(f);
    }
    fflush(stdout);
    return 0;
}

static int child(const char *file)
{
    FILE *f = fopen(file, "w");
    HANDLE in = GetStdHandle(STD_INPUT_HANDLE), out = GetStdHandle(STD_OUTPUT_HANDLE), err = GetStdHandle(STD_ERROR_HANDLE);
    DWORD mode = 0, n = 0;
    CONSOLE_SCREEN_BUFFER_INFO info;
    INPUT_RECORD record;
    char bytes[16];
    BOOL ok;
    if (!f) return 2;
    fprintf(f, "standard handles: %s %s %s, file types %lu %lu %lu\n", in ? "one" : "none", out ? "one" : "none", err ? "one" : "none", GetFileType(in), GetFileType(out), GetFileType(err));
    fprintf(f, "GetConsoleWindow: %s\n", GetConsoleWindow() ? "one" : "none");
    fflush(f);
    ok = GetConsoleMode(in, &mode);
    fprintf(f, "GetConsoleMode of the input: %d %#lx error %lu\n", ok, mode, ok ? 0 : GetLastError());
    ok = GetConsoleMode(out, &mode);
    fprintf(f, "GetConsoleMode of the output: %d %#lx error %lu\n", ok, mode, ok ? 0 : GetLastError());
    fprintf(f, "GetConsoleCP: %u, GetConsoleOutputCP: %u\n", GetConsoleCP(), GetConsoleOutputCP());
    fflush(f);
    ok = WriteConsoleW(out, L"wide", 4, &n, NULL);
    fprintf(f, "WriteConsoleW: %d wrote %lu\n", ok, n);
    ok = WriteConsoleA(out, "narrow", 6, &n, NULL);
    fprintf(f, "WriteConsoleA: %d wrote %lu\n", ok, n);
    ok = WriteFile(out, "raw", 3, &n, NULL);
    fprintf(f, "WriteFile: %d wrote %lu\n", ok, n);
    fflush(f);
    memset(&info, 0, sizeof info);
    ok = GetConsoleScreenBufferInfo(out, &info);
    fprintf(f, "GetConsoleScreenBufferInfo: %d size %dx%d window %d,%d-%d,%d largest %dx%d attributes %#x\n", ok, info.dwSize.X, info.dwSize.Y, info.srWindow.Left, info.srWindow.Top, info.srWindow.Right, info.srWindow.Bottom, info.dwMaximumWindowSize.X, info.dwMaximumWindowSize.Y, info.wAttributes);
    ok = SetConsoleMode(in, 0x1f0);
    fprintf(f, "SetConsoleMode of the input: %d\n", ok);
    fflush(f);
    memset(&record, 0, sizeof record);
    ok = ReadConsoleInputW(in, &record, 1, &n);
    fprintf(f, "ReadConsoleInputW: %d read %lu type %u char %#x\n", ok, n, record.EventType, record.Event.KeyEvent.uChar.UnicodeChar);
    ok = SetConsoleTitleW(L"t");
    fprintf(f, "SetConsoleTitleW: %d\n", ok);
    fflush(f);
    memset(bytes, 0, sizeof bytes);
    ok = ReadFile(in, bytes, 8, &n, NULL);
    fprintf(f, "ReadFile: %d read %lu %02x %02x %02x %02x\n", ok, n, bytes[0], bytes[1], bytes[2], bytes[3]);
    fclose(f);
    return 0;
}

int wmain(int argc, wchar_t **argv)
{
    if (argc >= 3 && !wcscmp(argv[1], L"child")) {
        char file[MAX_PATH];
        WideCharToMultiByte(CP_ACP, 0, argv[2], -1, file, sizeof file, NULL, NULL);
        return child(file);
    }
    {
        wchar_t self[MAX_PATH];
        GetModuleFileNameW(NULL, self, MAX_PATH);
        return host(self);
    }
}
