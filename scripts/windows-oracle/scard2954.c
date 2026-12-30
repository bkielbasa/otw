/* What WinSCard's functions answer on a computer with no smart card
 * reader (#2954): KeePassXC calls them as it starts.
 *
 *   cl /nologo /W3 /MT scard2954.c winscard.lib advapi32.lib
 *
 * Prints one line per call: `NAME(ARGS) = CODE [outs]`, the code in hex.
 * A context or card handle is printed as `zero`, `nonzero` or `-1`, never
 * its value. Run once per state of the Smart Card service (the workflow
 * stops and starts it); the first line says which state it found.
 */
#include <windows.h>
#include <winscard.h>
#include <stdio.h>
#include <string.h>

static const char *handle_text(ULONG_PTR h)
{
    if (h == 0) return "zero";
    if (h == (ULONG_PTR)-1) return "-1";
    return "nonzero";
}

static void service_state(void)
{
    SC_HANDLE manager = OpenSCManagerA(NULL, NULL, SC_MANAGER_CONNECT);
    SC_HANDLE service = manager ? OpenServiceA(manager, "SCardSvr", SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG) : NULL;
    SERVICE_STATUS status;
    union { QUERY_SERVICE_CONFIGA config; char bytes[4096]; } config;
    DWORD needed = 0;
    if (!service) {
        printf("service SCardSvr: not opened, error %lu\n", GetLastError());
    } else {
        memset(&status, 0, sizeof status);
        QueryServiceStatus(service, &status);
        memset(&config, 0, sizeof config);
        QueryServiceConfigA(service, &config.config, sizeof config, &needed);
        printf("service SCardSvr: state %lu start type %lu\n", status.dwCurrentState, config.config.dwStartType);
        CloseServiceHandle(service);
    }
    if (manager) CloseServiceHandle(manager);
}

static void list(const char *what, SCARDCONTEXT context)
{
    char buffer[512];
    DWORD length;
    LPSTR allocated = NULL;
    LONG code;

    length = 0xdead;
    code = SCardListReadersA(context, NULL, NULL, &length);
    printf("SCardListReadersA(%s, NULL, NULL, &len=0xdead) = 0x%08lX len=0x%lx\n", what, (unsigned long)code, length);

    memset(buffer, 'x', sizeof buffer);
    length = sizeof buffer;
    code = SCardListReadersA(context, NULL, buffer, &length);
    printf("SCardListReadersA(%s, NULL, buffer, &len=512) = 0x%08lX len=0x%lx buffer[0]=0x%02x buffer[1]=0x%02x\n", what, (unsigned long)code, length,
           (unsigned char)buffer[0], (unsigned char)buffer[1]);

    length = SCARD_AUTOALLOCATE;
    code = SCardListReadersA(context, NULL, (LPSTR)&allocated, &length);
    printf("SCardListReadersA(%s, NULL, &pointer, &len=AUTOALLOCATE) = 0x%08lX len=0x%lx pointer=%s\n", what, (unsigned long)code, length,
           allocated ? "set" : "NULL");
    if (code == SCARD_S_SUCCESS && allocated) SCardFreeMemory(context, allocated);

    code = SCardListReadersA(context, NULL, NULL, NULL);
    printf("SCardListReadersA(%s, NULL, NULL, NULL) = 0x%08lX\n", what, (unsigned long)code);
}

static void card_calls(const char *what, SCARDHANDLE card)
{
    char name[64];
    BYTE atr[64], send[5] = {0x00, 0xA4, 0x04, 0x00, 0x00}, receive[64];
    DWORD name_length = sizeof name, state = 0xdead, protocol = 0xdead, atr_length = sizeof atr, receive_length = sizeof receive;
    LONG code;

    code = SCardStatusA(card, name, &name_length, &state, &protocol, atr, &atr_length);
    printf("SCardStatusA(%s) = 0x%08lX name_len=0x%lx state=0x%lx protocol=0x%lx atr_len=0x%lx\n", what, (unsigned long)code, name_length, state, protocol, atr_length);
    code = SCardBeginTransaction(card);
    printf("SCardBeginTransaction(%s) = 0x%08lX\n", what, (unsigned long)code);
    code = SCardTransmit(card, SCARD_PCI_T1, send, sizeof send, NULL, receive, &receive_length);
    printf("SCardTransmit(%s, T1, 5 bytes) = 0x%08lX received=0x%lx\n", what, (unsigned long)code, receive_length);
    code = SCardEndTransaction(card, SCARD_LEAVE_CARD);
    printf("SCardEndTransaction(%s, LEAVE) = 0x%08lX\n", what, (unsigned long)code);
    protocol = 0xdead;
    code = SCardReconnect(card, SCARD_SHARE_SHARED, SCARD_PROTOCOL_T0 | SCARD_PROTOCOL_T1, SCARD_RESET_CARD, &protocol);
    printf("SCardReconnect(%s, SHARED, T0|T1, RESET) = 0x%08lX protocol=0x%lx\n", what, (unsigned long)code, protocol);
    code = SCardDisconnect(card, SCARD_LEAVE_CARD);
    printf("SCardDisconnect(%s, LEAVE) = 0x%08lX\n", what, (unsigned long)code);
}

static void context_calls(const char *what, SCARDCONTEXT context)
{
    SCARDHANDLE card;
    DWORD protocol;
    LONG code;

    code = SCardIsValidContext(context);
    printf("SCardIsValidContext(%s) = 0x%08lX\n", what, (unsigned long)code);
    list(what, context);
    card = (SCARDHANDLE)0xdead;
    protocol = 0xdead;
    code = SCardConnectA(context, "No Such Reader 0", SCARD_SHARE_SHARED, SCARD_PROTOCOL_T0 | SCARD_PROTOCOL_T1, &card, &protocol);
    printf("SCardConnectA(%s, \"No Such Reader 0\", SHARED, T0|T1) = 0x%08lX card=%s protocol=0x%lx\n", what, (unsigned long)code,
           card == (SCARDHANDLE)0xdead ? "untouched" : handle_text(card), protocol);
    card = (SCARDHANDLE)0xdead;
    protocol = 0xdead;
    code = SCardConnectA(context, "", SCARD_SHARE_SHARED, SCARD_PROTOCOL_T0 | SCARD_PROTOCOL_T1, &card, &protocol);
    printf("SCardConnectA(%s, \"\", SHARED, T0|T1) = 0x%08lX card=%s protocol=0x%lx\n", what, (unsigned long)code,
           card == (SCARDHANDLE)0xdead ? "untouched" : handle_text(card), protocol);
}

static void establish(const char *scope_name, DWORD scope)
{
    SCARDCONTEXT context = (SCARDCONTEXT)0xdead;
    LONG code;
    char what[32];

    code = SCardEstablishContext(scope, NULL, NULL, &context);
    printf("SCardEstablishContext(%s) = 0x%08lX context=%s\n", scope_name, (unsigned long)code,
           context == (SCARDCONTEXT)0xdead ? "untouched" : handle_text(context));
    if (code != SCARD_S_SUCCESS) return;
    sprintf(what, "%s context", scope_name);
    context_calls(what, context);
    code = SCardReleaseContext(context);
    printf("SCardReleaseContext(%s) = 0x%08lX\n", what, (unsigned long)code);
    code = SCardIsValidContext(context);
    printf("SCardIsValidContext(released %s) = 0x%08lX\n", what, (unsigned long)code);
    code = SCardReleaseContext(context);
    printf("SCardReleaseContext(released %s) = 0x%08lX\n", what, (unsigned long)code);
}

int main(void)
{
    LONG code;

    service_state();
    printf("pointer size %u, sizeof(SCARD_IO_REQUEST) %u\n", (unsigned)sizeof(void *), (unsigned)sizeof(SCARD_IO_REQUEST));
    printf("g_rgSCardT0Pci: protocol=0x%lx length=0x%lx\n", g_rgSCardT0Pci.dwProtocol, g_rgSCardT0Pci.cbPciLength);
    printf("g_rgSCardT1Pci: protocol=0x%lx length=0x%lx\n", g_rgSCardT1Pci.dwProtocol, g_rgSCardT1Pci.cbPciLength);
    printf("g_rgSCardRawPci: protocol=0x%lx length=0x%lx\n", g_rgSCardRawPci.dwProtocol, g_rgSCardRawPci.cbPciLength);

    context_calls("0", 0);
    code = SCardReleaseContext(0);
    printf("SCardReleaseContext(0) = 0x%08lX\n", (unsigned long)code);
    context_calls("0x1234", (SCARDCONTEXT)0x1234);
    code = SCardReleaseContext((SCARDCONTEXT)0x1234);
    printf("SCardReleaseContext(0x1234) = 0x%08lX\n", (unsigned long)code);
    card_calls("0", 0);
    card_calls("0x1234", (SCARDHANDLE)0x1234);

    code = SCardEstablishContext(SCARD_SCOPE_SYSTEM, NULL, NULL, NULL);
    printf("SCardEstablishContext(SYSTEM, out NULL) = 0x%08lX\n", (unsigned long)code);
    code = SCardEstablishContext(7, NULL, NULL, NULL);
    printf("SCardEstablishContext(scope 7, out NULL) = 0x%08lX\n", (unsigned long)code);
    establish("USER", SCARD_SCOPE_USER);
    establish("SYSTEM", SCARD_SCOPE_SYSTEM);
    service_state();
    return 0;
}
