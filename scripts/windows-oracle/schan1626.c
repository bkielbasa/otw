/* SChannel's TLS client as .NET's SslStream drives it (#1626), against
 * `openssl s_server` on loopback with the test certificates of
 * crates/otw-win32-crypto/src/win32/nt6/testdata/schannel1626 (a server
 * certificate for localhost under a CA under a root nobody trusts):
 * structure sizes; the Schannel package's info; AcquireCredentialsHandle
 * with SCH_CREDENTIALS and SCHANNEL_CRED; every InitializeSecurityContext
 * call of each handshake (status, the records it was given, the output
 * token, SECBUFFER_EXTRA and SECBUFFER_MISSING, the context's attributes),
 * a flight given cut short; QueryContextAttributes after the handshake for
 * each attribute (the remote certificate context and its store, the
 * connection and cipher info, ALPN, bindings, ...); EncryptMessage and
 * DecryptMessage on the request and the reply, SEC_I_RENEGOTIATE for
 * TLS 1.3's tickets, SEC_I_CONTEXT_EXPIRED for close_notify; the shutdown
 * token; automatic validation of an untrusted chain.
 *
 * Built 32- and 64-bit: cl /nologo /W3 schan1626.c secur32.lib crypt32.lib ws2_32.lib
 * Run: schan1626.exe (the servers listen on 127.0.0.1:44330..44336, see
 * schan1626.yml)
 */
#define _WIN32_WINNT 0x0A00
#define _CRT_SECURE_NO_WARNINGS
#define SECURITY_WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <wincrypt.h>
#include <security.h>
#define SCHANNEL_USE_BLACKLISTS
#include <subauth.h>
#include <schannel.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>

static void hex(const char *label, const void *data, unsigned long size, unsigned long max)
{
    const unsigned char *b = (const unsigned char *)data;
    unsigned long i;
    printf("%s (%lu):", label, size);
    for (i = 0; i < size && i < max; i++)
        printf(" %02X", b[i]);
    if (size > max)
        printf(" ...");
    printf("\n");
}

/* The TLS records in bytes: type/length, and the handshake types. */
static void records(const char *label, const unsigned char *b, unsigned long size)
{
    unsigned long at = 0;
    printf("%s %lu:", label, size);
    while (at + 5 <= size) {
        unsigned long len = ((unsigned long)b[at + 3] << 8) | b[at + 4];
        printf(" [%u %02X%02X %lu", b[at], b[at + 1], b[at + 2], len);
        if (b[at] == 22 && at + 5 + len <= size && len >= 4)
            printf(" hs%u", b[at + 5]);
        if (b[at] == 21 && at + 5 + len <= size && len >= 2)
            printf(" alert%u.%u", b[at + 5], b[at + 6]);
        if (at + 5 + len > size)
            printf(" cut:%lu", size - at - 5);
        printf("]");
        at += 5 + len;
    }
    if (at < size)
        printf(" +%lu", size - at);
    printf("\n");
}

static void sizes(void)
{
    printf("== sizes\n");
    printf("SecBuffer %u cbBuffer %u BufferType %u pvBuffer %u\n", (unsigned)sizeof(SecBuffer),
           (unsigned)offsetof(SecBuffer, cbBuffer), (unsigned)offsetof(SecBuffer, BufferType), (unsigned)offsetof(SecBuffer, pvBuffer));
    printf("SecBufferDesc %u ulVersion %u cBuffers %u pBuffers %u\n", (unsigned)sizeof(SecBufferDesc),
           (unsigned)offsetof(SecBufferDesc, ulVersion), (unsigned)offsetof(SecBufferDesc, cBuffers), (unsigned)offsetof(SecBufferDesc, pBuffers));
    printf("SecPkgInfoW %u fCapabilities %u wVersion %u wRPCID %u cbMaxToken %u Name %u Comment %u\n", (unsigned)sizeof(SecPkgInfoW),
           (unsigned)offsetof(SecPkgInfoW, fCapabilities), (unsigned)offsetof(SecPkgInfoW, wVersion), (unsigned)offsetof(SecPkgInfoW, wRPCID),
           (unsigned)offsetof(SecPkgInfoW, cbMaxToken), (unsigned)offsetof(SecPkgInfoW, Name), (unsigned)offsetof(SecPkgInfoW, Comment));
    printf("SecHandle %u TimeStamp %u\n", (unsigned)sizeof(SecHandle), (unsigned)sizeof(TimeStamp));
    printf("SCHANNEL_CRED %u dwVersion %u cCreds %u paCred %u hRootStore %u cMappers %u aphMappers %u cSupportedAlgs %u palgSupportedAlgs %u grbitEnabledProtocols %u dwMinimumCipherStrength %u dwMaximumCipherStrength %u dwSessionLifespan %u dwFlags %u dwCredFormat %u\n",
           (unsigned)sizeof(SCHANNEL_CRED), (unsigned)offsetof(SCHANNEL_CRED, dwVersion), (unsigned)offsetof(SCHANNEL_CRED, cCreds),
           (unsigned)offsetof(SCHANNEL_CRED, paCred), (unsigned)offsetof(SCHANNEL_CRED, hRootStore), (unsigned)offsetof(SCHANNEL_CRED, cMappers),
           (unsigned)offsetof(SCHANNEL_CRED, aphMappers), (unsigned)offsetof(SCHANNEL_CRED, cSupportedAlgs),
           (unsigned)offsetof(SCHANNEL_CRED, palgSupportedAlgs), (unsigned)offsetof(SCHANNEL_CRED, grbitEnabledProtocols),
           (unsigned)offsetof(SCHANNEL_CRED, dwMinimumCipherStrength), (unsigned)offsetof(SCHANNEL_CRED, dwMaximumCipherStrength),
           (unsigned)offsetof(SCHANNEL_CRED, dwSessionLifespan), (unsigned)offsetof(SCHANNEL_CRED, dwFlags), (unsigned)offsetof(SCHANNEL_CRED, dwCredFormat));
    printf("SCH_CREDENTIALS %u dwVersion %u dwCredFormat %u cCreds %u paCred %u hRootStore %u cMappers %u aphMappers %u dwSessionLifespan %u dwFlags %u cTlsParameters %u pTlsParameters %u\n",
           (unsigned)sizeof(SCH_CREDENTIALS), (unsigned)offsetof(SCH_CREDENTIALS, dwVersion), (unsigned)offsetof(SCH_CREDENTIALS, dwCredFormat),
           (unsigned)offsetof(SCH_CREDENTIALS, cCreds), (unsigned)offsetof(SCH_CREDENTIALS, paCred), (unsigned)offsetof(SCH_CREDENTIALS, hRootStore),
           (unsigned)offsetof(SCH_CREDENTIALS, cMappers), (unsigned)offsetof(SCH_CREDENTIALS, aphMappers),
           (unsigned)offsetof(SCH_CREDENTIALS, dwSessionLifespan), (unsigned)offsetof(SCH_CREDENTIALS, dwFlags),
           (unsigned)offsetof(SCH_CREDENTIALS, cTlsParameters), (unsigned)offsetof(SCH_CREDENTIALS, pTlsParameters));
    printf("TLS_PARAMETERS %u cAlpnIds %u rgstrAlpnIds %u grbitDisabledProtocols %u cDisabledCrypto %u pDisabledCrypto %u dwFlags %u\n",
           (unsigned)sizeof(TLS_PARAMETERS), (unsigned)offsetof(TLS_PARAMETERS, cAlpnIds), (unsigned)offsetof(TLS_PARAMETERS, rgstrAlpnIds),
           (unsigned)offsetof(TLS_PARAMETERS, grbitDisabledProtocols), (unsigned)offsetof(TLS_PARAMETERS, cDisabledCrypto),
           (unsigned)offsetof(TLS_PARAMETERS, pDisabledCrypto), (unsigned)offsetof(TLS_PARAMETERS, dwFlags));
    printf("StreamSizes %u ConnectionInfo %u CipherInfo %u szCipherSuite %u szCipher %u dwCipherLen %u szHash %u dwHashLen %u szExchange %u dwMinExchangeLen %u szCertificate %u dwKeyType %u\n",
           (unsigned)sizeof(SecPkgContext_StreamSizes), (unsigned)sizeof(SecPkgContext_ConnectionInfo), (unsigned)sizeof(SecPkgContext_CipherInfo),
           (unsigned)offsetof(SecPkgContext_CipherInfo, szCipherSuite), (unsigned)offsetof(SecPkgContext_CipherInfo, szCipher),
           (unsigned)offsetof(SecPkgContext_CipherInfo, dwCipherLen), (unsigned)offsetof(SecPkgContext_CipherInfo, szHash),
           (unsigned)offsetof(SecPkgContext_CipherInfo, dwHashLen), (unsigned)offsetof(SecPkgContext_CipherInfo, szExchange),
           (unsigned)offsetof(SecPkgContext_CipherInfo, dwMinExchangeLen), (unsigned)offsetof(SecPkgContext_CipherInfo, szCertificate),
           (unsigned)offsetof(SecPkgContext_CipherInfo, dwKeyType));
    printf("ApplicationProtocol %u ProtoNegoExt %u ProtocolIdSize %u ProtocolId %u\n", (unsigned)sizeof(SecPkgContext_ApplicationProtocol),
           (unsigned)offsetof(SecPkgContext_ApplicationProtocol, ProtoNegoExt), (unsigned)offsetof(SecPkgContext_ApplicationProtocol, ProtocolIdSize),
           (unsigned)offsetof(SecPkgContext_ApplicationProtocol, ProtocolId));
    printf("Bindings %u Bindings.Bindings %u SEC_CHANNEL_BINDINGS %u IssuerListInfoEx %u SessionInfo %u\n", (unsigned)sizeof(SecPkgContext_Bindings),
           (unsigned)offsetof(SecPkgContext_Bindings, Bindings), (unsigned)sizeof(SEC_CHANNEL_BINDINGS),
           (unsigned)sizeof(SecPkgContext_IssuerListInfoEx), (unsigned)sizeof(SecPkgContext_SessionInfo));
    printf("SEC_APPLICATION_PROTOCOLS ProtocolLists %u LIST ProtocolListSize %u ProtocolList %u\n",
           (unsigned)offsetof(SEC_APPLICATION_PROTOCOLS, ProtocolLists), (unsigned)offsetof(SEC_APPLICATION_PROTOCOL_LIST, ProtocolListSize),
           (unsigned)offsetof(SEC_APPLICATION_PROTOCOL_LIST, ProtocolList));
}

static void package(const SecPkgInfoW *p)
{
    printf("package '%ls' caps %08lX version %u rpcid %u maxtoken %lu comment '%ls'\n", p->Name, p->fCapabilities, p->wVersion,
           p->wRPCID, p->cbMaxToken, p->Comment ? p->Comment : L"");
}

static void packages(void)
{
    ULONG count = 0, i;
    SecPkgInfoW *list = NULL;
    SECURITY_STATUS s;
    const wchar_t *names[] = {UNISP_NAME_W, L"Schannel", L"Default TLS SSP", L"schannel", L"Microsoft TLS 1.0"};
    printf("== packages\n");
    s = EnumerateSecurityPackagesW(&count, &list);
    printf("EnumerateSecurityPackagesW %08lX count %lu\n", s, count);
    for (i = 0; s == SEC_E_OK && i < count; i++)
        package(&list[i]);
    if (list)
        FreeContextBuffer(list);
    for (i = 0; i < sizeof(names) / sizeof(names[0]); i++) {
        SecPkgInfoW *info = NULL;
        s = QuerySecurityPackageInfoW((wchar_t *)names[i], &info);
        printf("QuerySecurityPackageInfoW '%ls' %08lX\n", names[i], s);
        if (s == SEC_E_OK) {
            package(info);
            FreeContextBuffer(info);
        }
    }
}

/* .NET 8's credential flags. */
#define NET_FLAGS (SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS | SCH_SEND_AUX_RECORD | SCH_USE_STRONG_CRYPTO)

static SECURITY_STATUS credentials(int sch, DWORD flags, DWORD use, CredHandle *cred)
{
    TimeStamp expiry;
    SECURITY_STATUS s;
    SCH_CREDENTIALS c;
    SCHANNEL_CRED old;
    memset(&c, 0, sizeof c);
    memset(&old, 0, sizeof old);
    c.dwVersion = SCH_CREDENTIALS_VERSION;
    c.dwFlags = flags;
    old.dwVersion = SCHANNEL_CRED_VERSION;
    old.dwFlags = flags;
    expiry.QuadPart = 0x1111;
    s = AcquireCredentialsHandleW(NULL, UNISP_NAME_W, use, NULL, sch ? (void *)&c : (void *)&old, NULL, NULL, cred, &expiry);
    printf("AcquireCredentialsHandleW %s flags %08lX use %lu: %08lX expiry %016llX\n", sch ? "SCH_CREDENTIALS" : "SCHANNEL_CRED", flags, use, s,
           (unsigned long long)expiry.QuadPart);
    return s;
}

static void acquire(void)
{
    CredHandle cred;
    TimeStamp expiry;
    SECURITY_STATUS s;
    SCH_CREDENTIALS c;
    printf("== acquire\n");
    if (credentials(1, NET_FLAGS, SECPKG_CRED_OUTBOUND, &cred) == SEC_E_OK)
        printf("FreeCredentialsHandle %08lX\n", FreeCredentialsHandle(&cred));
    if (credentials(0, NET_FLAGS, SECPKG_CRED_OUTBOUND, &cred) == SEC_E_OK)
        printf("FreeCredentialsHandle %08lX\n", FreeCredentialsHandle(&cred));
    if (credentials(1, NET_FLAGS, SECPKG_CRED_INBOUND, &cred) == SEC_E_OK)
        FreeCredentialsHandle(&cred);
    s = AcquireCredentialsHandleW(NULL, UNISP_NAME_W, SECPKG_CRED_OUTBOUND, NULL, NULL, NULL, NULL, &cred, &expiry);
    printf("AcquireCredentialsHandleW no data: %08lX\n", s);
    if (s == SEC_E_OK)
        FreeCredentialsHandle(&cred);
    memset(&c, 0, sizeof c);
    c.dwVersion = 99;
    s = AcquireCredentialsHandleW(NULL, UNISP_NAME_W, SECPKG_CRED_OUTBOUND, NULL, &c, NULL, NULL, &cred, &expiry);
    printf("AcquireCredentialsHandleW version 99: %08lX\n", s);
    if (s == SEC_E_OK)
        FreeCredentialsHandle(&cred);
    s = AcquireCredentialsHandleW(NULL, L"No Such Package", SECPKG_CRED_OUTBOUND, NULL, NULL, NULL, NULL, &cred, &expiry);
    printf("AcquireCredentialsHandleW unknown package: %08lX\n", s);
    s = AcquireCredentialsHandleW(NULL, L"Default TLS SSP", SECPKG_CRED_OUTBOUND, NULL, NULL, NULL, NULL, &cred, &expiry);
    printf("AcquireCredentialsHandleW Default TLS SSP: %08lX\n", s);
    if (s == SEC_E_OK)
        FreeCredentialsHandle(&cred);
}

static SOCKET connect_to(int port)
{
    SOCKET sock = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    struct sockaddr_in a;
    DWORD timeout = 3000;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_port = htons((u_short)port);
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (connect(sock, (struct sockaddr *)&a, sizeof a)) {
        printf("connect %d failed %d\n", port, WSAGetLastError());
        closesocket(sock);
        return INVALID_SOCKET;
    }
    setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, (const char *)&timeout, sizeof timeout);
    return sock;
}

/* Everything the server sends within the time out (after a pause, so a
 * flight comes whole). */
static unsigned long receive(SOCKET sock, unsigned char *buffer, unsigned long have, unsigned long room, int once)
{
    Sleep(300);
    for (;;) {
        u_long pending = 0;
        int n = recv(sock, (char *)buffer + have, (int)(room - have), 0);
        if (n <= 0)
            break;
        have += (unsigned long)n;
        ioctlsocket(sock, FIONREAD, &pending);
        if (once && pending == 0)
            break;
    }
    return have;
}

static void send_all(SOCKET sock, const void *data, unsigned long size)
{
    if (size)
        send(sock, (const char *)data, (int)size, 0);
}

static const char *buffer_type(unsigned long type)
{
    static char text[16];
    switch (type & 0xFFFF) {
    case SECBUFFER_EMPTY: return "EMPTY";
    case SECBUFFER_DATA: return "DATA";
    case SECBUFFER_TOKEN: return "TOKEN";
    case SECBUFFER_EXTRA: return "EXTRA";
    case SECBUFFER_STREAM_TRAILER: return "TRAILER";
    case SECBUFFER_STREAM_HEADER: return "HEADER";
    case SECBUFFER_MISSING: return "MISSING";
    case SECBUFFER_ALERT: return "ALERT";
    case SECBUFFER_APPLICATION_PROTOCOLS: return "ALPN";
    }
    sprintf(text, "%lu", type);
    return text;
}

static void show_buffers(const char *label, SecBufferDesc *desc, const unsigned char *base)
{
    unsigned long i;
    printf("  %s:", label);
    for (i = 0; i < desc->cBuffers; i++) {
        SecBuffer *b = &desc->pBuffers[i];
        printf(" %s/%lu", buffer_type(b->BufferType), b->cbBuffer);
        if (base && b->pvBuffer)
            printf("@%ld", (long)((const unsigned char *)b->pvBuffer - base));
        else if (!b->pvBuffer)
            printf("@null");
    }
    printf("\n");
}

static int query(CtxtHandle *ctx, unsigned long attribute, const char *name, void *out)
{
    SECURITY_STATUS s = 0x7777;
    __try {
        s = QueryContextAttributesW(ctx, attribute, out);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("  query %s (%lu): exception %08lX\n", name, attribute, GetExceptionCode());
        return 0;
    }
    printf("  query %s (%lu): %08lX\n", name, attribute, s);
    return s == SEC_E_OK;
}

static void show_store(PCCERT_CONTEXT context)
{
    PCCERT_CONTEXT e = NULL;
    int count = 0;
    char name[256];
    CertGetNameStringA(context, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
    printf("    context encoding %lu size %lu name '%s' store %s\n", context->dwCertEncodingType, context->cbCertEncoded, name,
           context->hCertStore ? "set" : "null");
    while ((e = CertEnumCertificatesInStore(context->hCertStore, e)) != NULL) {
        CertGetNameStringA(e, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
        printf("    store[%d] size %lu name '%s'%s\n", count, e->cbCertEncoded, name, e == context ? " (the context)" : "");
        count++;
    }
    printf("    store holds %d\n", count);
}

static void attributes(CtxtHandle *ctx, int full)
{
    unsigned char out[4096];
    unsigned long generic[] = {0, 1, 2, 5, 6, 7, 0x55, 0x56, 0x57, 0x58, 0x5B, 0x5D, 0x5E, 0x5F, 0x60, 0x61, 0x63, 0x66, 0x68, 0x6E};
    unsigned long i;
    memset(out, 0, sizeof out);
    if (query(ctx, SECPKG_ATTR_STREAM_SIZES, "STREAM_SIZES", out)) {
        SecPkgContext_StreamSizes *z = (SecPkgContext_StreamSizes *)out;
        printf("    header %lu trailer %lu max %lu buffers %lu block %lu\n", z->cbHeader, z->cbTrailer, z->cbMaximumMessage, z->cBuffers, z->cbBlockSize);
    }
    memset(out, 0, sizeof out);
    if (query(ctx, SECPKG_ATTR_CONNECTION_INFO, "CONNECTION_INFO", out)) {
        SecPkgContext_ConnectionInfo *c = (SecPkgContext_ConnectionInfo *)out;
        printf("    protocol %08lX cipher %08X strength %lu hash %08X strength %lu exch %08X strength %lu\n", c->dwProtocol, c->aiCipher,
               c->dwCipherStrength, c->aiHash, c->dwHashStrength, c->aiExch, c->dwExchStrength);
    }
    memset(out, 0, sizeof out);
    ((SecPkgContext_CipherInfo *)out)->dwVersion = SECPKGCONTEXT_CIPHERINFO_V1;
    if (query(ctx, SECPKG_ATTR_CIPHER_INFO, "CIPHER_INFO", out)) {
        SecPkgContext_CipherInfo *c = (SecPkgContext_CipherInfo *)out;
        printf("    version %lu protocol %08lX suite %04lX base %04lX '%ls' cipher '%ls' len %lu block %lu hash '%ls' len %lu exchange '%ls' min %lu max %lu certificate '%ls' keytype %lu\n",
               c->dwVersion, c->dwProtocol, c->dwCipherSuite, c->dwBaseCipherSuite, c->szCipherSuite, c->szCipher, c->dwCipherLen,
               c->dwCipherBlockLen, c->szHash, c->dwHashLen, c->szExchange, c->dwMinExchangeLen, c->dwMaxExchangeLen, c->szCertificate,
               c->dwKeyType);
    }
    memset(out, 0, sizeof out);
    if (query(ctx, SECPKG_ATTR_APPLICATION_PROTOCOL, "APPLICATION_PROTOCOL", out)) {
        SecPkgContext_ApplicationProtocol *a = (SecPkgContext_ApplicationProtocol *)out;
        printf("    status %d ext %d size %u '%.*s'\n", a->ProtoNegoStatus, a->ProtoNegoExt, a->ProtocolIdSize, a->ProtocolIdSize, a->ProtocolId);
    }
    {
        PCCERT_CONTEXT remote = NULL, again = NULL;
        if (query(ctx, SECPKG_ATTR_REMOTE_CERT_CONTEXT, "REMOTE_CERT_CONTEXT", &remote) && remote) {
            show_store(remote);
            if (query(ctx, SECPKG_ATTR_REMOTE_CERT_CONTEXT, "REMOTE_CERT_CONTEXT again", &again) && again) {
                printf("    again %s, same store %s\n", again == remote ? "the same context" : "another context",
                       again->hCertStore == remote->hCertStore ? "yes" : "no");
                CertFreeCertificateContext(again);
            }
            CertFreeCertificateContext(remote);
        }
        remote = NULL;
        if (query(ctx, 0x67 /* SECPKG_ATTR_REMOTE_CERT_CHAIN */, "REMOTE_CERT_CHAIN", &remote) && remote) {
            show_store(remote);
            CertFreeCertificateContext(remote);
        }
        remote = (PCCERT_CONTEXT)1;
        query(ctx, SECPKG_ATTR_LOCAL_CERT_CONTEXT, "LOCAL_CERT_CONTEXT", &remote);
        printf("    local %p\n", (void *)remote);
    }
    memset(out, 0, sizeof out);
    if (query(ctx, SECPKG_ATTR_ISSUER_LIST_EX, "ISSUER_LIST_EX", out)) {
        SecPkgContext_IssuerListInfoEx *l = (SecPkgContext_IssuerListInfoEx *)out;
        printf("    issuers %lu list %s\n", l->cIssuers, l->aIssuers ? "set" : "null");
    }
    memset(out, 0, sizeof out);
    if (query(ctx, 0x6E /* SECPKG_ATTR_CONNECTION_INFO_EX */, "CONNECTION_INFO_EX", out)) {
        /* dwVersion, dwProtocol, szCipher[64], dwCipherStrength, szHash[64],
         * dwHashStrength, szExchange[64], dwExchStrength */
        printf("    version %lu protocol %08lX cipher '%ls' %lu hash '%ls' %lu exchange '%ls' %lu\n", *(DWORD *)out, *(DWORD *)(out + 4),
               (wchar_t *)(out + 8), *(DWORD *)(out + 136), (wchar_t *)(out + 140), *(DWORD *)(out + 268), (wchar_t *)(out + 272),
               *(DWORD *)(out + 400));
    }
    if (!full)
        return;
    for (i = SECPKG_ATTR_UNIQUE_BINDINGS; i <= SECPKG_ATTR_ENDPOINT_BINDINGS; i++) {
        memset(out, 0, sizeof out);
        if (query(ctx, i, i == SECPKG_ATTR_UNIQUE_BINDINGS ? "UNIQUE_BINDINGS" : "ENDPOINT_BINDINGS", out)) {
            SecPkgContext_Bindings *b = (SecPkgContext_Bindings *)out;
            printf("    length %lu\n", b->BindingsLength);
            if (b->Bindings) {
                hex("    bindings", b->Bindings, b->BindingsLength, 200);
                FreeContextBuffer(b->Bindings);
            }
        }
    }
    memset(out, 0, sizeof out);
    if (query(ctx, SECPKG_ATTR_SESSION_INFO, "SESSION_INFO", out)) {
        SecPkgContext_SessionInfo *z = (SecPkgContext_SessionInfo *)out;
        printf("    flags %08lX id size %lu\n", z->dwFlags, z->cbSessionId);
    }
    for (i = 0; i < sizeof(generic) / sizeof(generic[0]); i++) {
        char label[16];
        sprintf(label, "%02lX", generic[i]);
        memset(out, 0, sizeof out);
        if (query(ctx, generic[i], label, out))
            hex("    bytes", out, 24, 24);
    }
}

/* Decrypt everything in `data`, as a reader does: one record a call. */
static int decrypt_all(CredHandle *cred, CtxtHandle *ctx, unsigned char *data, unsigned long have, int cut)
{
    int closed = 0;
    unsigned long calls = 0;
    while (have && calls++ < 64) {
        SecBuffer b[4];
        SecBufferDesc d = {SECBUFFER_VERSION, 4, b};
        SECURITY_STATUS s;
        unsigned long i, extra = 0;
        unsigned char *extra_at = NULL;
        unsigned long given = have;
        if (cut) {
            /* Round 1626b: in the header, then in the record. */
            given = cut;
            cut = cut == 3 && have > 10 ? 10 : 0;
        }
        memset(b, 0, sizeof b);
        b[0].BufferType = SECBUFFER_DATA;
        b[0].cbBuffer = given;
        b[0].pvBuffer = data;
        records("  decrypt given", data, given);
        s = DecryptMessage(ctx, &d, 0, NULL);
        printf("  DecryptMessage %08lX\n", s);
        show_buffers("buffers", &d, data);
        for (i = 0; i < 4; i++) {
            if (b[i].BufferType == SECBUFFER_DATA && s == SEC_E_OK && b[i].cbBuffer)
                printf("  plain '%.*s'\n", (int)(b[i].cbBuffer < 60 ? b[i].cbBuffer : 60), (char *)b[i].pvBuffer);
            if (b[i].BufferType == SECBUFFER_EXTRA) {
                extra = b[i].cbBuffer;
                extra_at = (unsigned char *)b[i].pvBuffer;
            }
        }
        if (s == SEC_E_INCOMPLETE_MESSAGE) {
            if (given < have)
                continue; /* the cut call: now the whole */
            break;
        }
        if (s == SEC_I_RENEGOTIATE) {
            /* TLS 1.3's post-handshake messages: given to the context. */
            SecBuffer ib[2], ob[1];
            SecBufferDesc id = {SECBUFFER_VERSION, 2, ib}, od = {SECBUFFER_VERSION, 1, ob};
            CredHandle none;
            unsigned long attrs = 0, given_r = 0;
            memset(ib, 0, sizeof ib);
            memset(ob, 0, sizeof ob);
            memset(&none, 0, sizeof none);
            ib[0].BufferType = SECBUFFER_TOKEN;
            ib[0].cbBuffer = extra;
            ib[0].pvBuffer = extra_at;
            given_r = extra;
            ib[1].BufferType = SECBUFFER_EMPTY;
            ob[0].BufferType = SECBUFFER_TOKEN;
            if (extra_at)
                records("  renegotiate given", extra_at, extra);
            s = InitializeSecurityContextW(cred, ctx, L"localhost", ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM | ISC_REQ_CONFIDENTIALITY | ISC_REQ_REPLAY_DETECT | ISC_REQ_SEQUENCE_DETECT,
                                           0, 0, &id, 0, NULL, &od, &attrs, NULL);
            printf("  renegotiate ISC %08lX attrs %08lX\n", s, attrs);
            show_buffers("in", &id, extra_at);
            show_buffers("out", &od, NULL);
            if (ob[0].pvBuffer)
                FreeContextBuffer(ob[0].pvBuffer);
            extra = 0;
            for (i = 0; i < 2; i++)
                if (ib[i].BufferType == SECBUFFER_EXTRA)
                    extra = ib[i].cbBuffer;
            if (extra) {
                memmove(data, extra_at + (given_r - extra), extra);
                have = extra;
                continue;
            }
            have = 0;
            break;
        }
        if (s == SEC_I_CONTEXT_EXPIRED)
            closed = 1;
        if (s != SEC_E_OK && s != SEC_I_CONTEXT_EXPIRED)
            break;
        if (extra && extra_at) {
            memmove(data, extra_at, extra);
            have = extra;
        } else {
            have = 0;
        }
        if (closed)
            break;
    }
    return closed;
}

static void encrypt_cases(CtxtHandle *ctx, SecPkgContext_StreamSizes *z)
{
    static unsigned char buffer[40000];
    SecBuffer b[4];
    SecBufferDesc d = {SECBUFFER_VERSION, 4, b};
    SECURITY_STATUS s;
    const char *text = "0123456789";
    unsigned long n = (unsigned long)strlen(text);
    /* A trailer one byte short. */
    memset(b, 0, sizeof b);
    b[0].BufferType = SECBUFFER_STREAM_HEADER; b[0].cbBuffer = z->cbHeader; b[0].pvBuffer = buffer;
    b[1].BufferType = SECBUFFER_DATA; b[1].cbBuffer = n; b[1].pvBuffer = buffer + z->cbHeader;
    memcpy(buffer + z->cbHeader, text, n);
    b[2].BufferType = SECBUFFER_STREAM_TRAILER; b[2].cbBuffer = z->cbTrailer - 1; b[2].pvBuffer = buffer + z->cbHeader + n;
    b[3].BufferType = SECBUFFER_EMPTY;
    s = EncryptMessage(ctx, 0, &d, 0);
    printf("  EncryptMessage short trailer %08lX\n", s);
    show_buffers("buffers", &d, buffer);
    /* A header one byte short. */
    b[0].cbBuffer = z->cbHeader - 1; b[1].cbBuffer = n; b[2].cbBuffer = z->cbTrailer; b[3].BufferType = SECBUFFER_EMPTY; b[3].cbBuffer = 0;
    s = EncryptMessage(ctx, 0, &d, 0);
    printf("  EncryptMessage short header %08lX\n", s);
    /* No EMPTY buffer: three. */
    b[0].cbBuffer = z->cbHeader; b[1].cbBuffer = n; b[2].cbBuffer = z->cbTrailer + 40;
    d.cBuffers = 3;
    s = EncryptMessage(ctx, 0, &d, 0);
    printf("  EncryptMessage three buffers, trailer room +40 %08lX\n", s);
    show_buffers("buffers", &d, buffer);
    if (s == SEC_E_OK)
        records("  record", buffer, b[0].cbBuffer + b[1].cbBuffer + b[2].cbBuffer);
    /* An empty message. */
    b[1].cbBuffer = 0; b[2].cbBuffer = z->cbTrailer;
    s = EncryptMessage(ctx, 0, &d, 0);
    printf("  EncryptMessage empty %08lX\n", s);
    show_buffers("buffers", &d, buffer);
    /* More than the largest message. */
    d.cBuffers = 4;
    b[0].cbBuffer = z->cbHeader; b[1].cbBuffer = z->cbMaximumMessage + 1; b[1].pvBuffer = buffer + z->cbHeader;
    b[2].cbBuffer = z->cbTrailer; b[2].pvBuffer = buffer + z->cbHeader + z->cbMaximumMessage + 1; b[3].BufferType = SECBUFFER_EMPTY; b[3].cbBuffer = 0;
    s = EncryptMessage(ctx, 0, &d, 0);
    printf("  EncryptMessage max+1 %08lX\n", s);
    show_buffers("buffers", &d, buffer);
    /* No header buffer. */
    b[0].BufferType = SECBUFFER_EMPTY; b[0].cbBuffer = 0; b[1].cbBuffer = n;
    s = EncryptMessage(ctx, 0, &d, 0);
    printf("  EncryptMessage no header %08lX\n", s);
}

struct run {
    const char *label;
    int port;
    int sch;            /* SCH_CREDENTIALS, else SCHANNEL_CRED */
    DWORD cred_flags;
    DWORD isc_flags;
    int alpn;           /* offer h2 and http/1.1 */
    int full;           /* every attribute, the request, the encrypt cases */
    const wchar_t *target;
    int no_alert;       /* round 1654: no SECBUFFER_ALERT among the outputs */
};

#define ISC_NET (ISC_REQ_REPLAY_DETECT | ISC_REQ_SEQUENCE_DETECT | ISC_REQ_CONFIDENTIALITY | ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM | ISC_REQ_EXTENDED_ERROR)

static void handshake(const struct run *r)
{
    static unsigned char data[65536];
    unsigned char alpn[64];
    CredHandle cred;
    CtxtHandle ctx;
    SOCKET sock;
    SECURITY_STATUS s;
    unsigned long have = 0, attrs = 0, step;
    int first = 1, cut_done = 0;
    SecPkgContext_StreamSizes z;
    memset(&ctx, 0, sizeof ctx);
    printf("== handshake %s port %d %s cred %08lX isc %08lX alpn %d target '%ls'\n", r->label, r->port, r->sch ? "SCH_CREDENTIALS" : "SCHANNEL_CRED",
           r->cred_flags, r->isc_flags, r->alpn, r->target ? r->target : L"(null)");
    if (credentials(r->sch, r->cred_flags, SECPKG_CRED_OUTBOUND, &cred) != SEC_E_OK)
        return;
    sock = connect_to(r->port);
    if (sock == INVALID_SOCKET) {
        FreeCredentialsHandle(&cred);
        return;
    }
    {
        SEC_APPLICATION_PROTOCOLS *p = (SEC_APPLICATION_PROTOCOLS *)alpn;
        static const unsigned char list[] = "\x02h2\x08http/1.1";
        memset(alpn, 0, sizeof alpn);
        p->ProtocolListsSize = (unsigned long)(offsetof(SEC_APPLICATION_PROTOCOL_LIST, ProtocolList) + 12);
        p->ProtocolLists[0].ProtoNegoExt = SecApplicationProtocolNegotiationExt_ALPN;
        p->ProtocolLists[0].ProtocolListSize = 12;
        memcpy(p->ProtocolLists[0].ProtocolList, list, 12);
    }
    for (step = 0; step < 20; step++) {
        SecBuffer ib[2], ob[2];
        SecBufferDesc id = {SECBUFFER_VERSION, 2, ib}, od = {SECBUFFER_VERSION, 2, ob};
        TimeStamp expiry;
        unsigned long given = have, i, extra = 0;
        memset(ib, 0, sizeof ib);
        memset(ob, 0, sizeof ob);
        ob[0].BufferType = SECBUFFER_TOKEN;
        ob[1].BufferType = SECBUFFER_ALERT;
        if (r->no_alert)
            od.cBuffers = 1;
        if (first) {
            if (r->alpn) {
                ib[0].BufferType = SECBUFFER_APPLICATION_PROTOCOLS;
                ib[0].cbBuffer = (unsigned long)(offsetof(SEC_APPLICATION_PROTOCOLS, ProtocolLists) + offsetof(SEC_APPLICATION_PROTOCOL_LIST, ProtocolList) + 12);
                ib[0].pvBuffer = alpn;
                id.cBuffers = 1;
            }
        } else {
            if (!cut_done && have > 10) {
                /* A flight cut short: in a record's header, then in a record. */
                unsigned long first_record = 5 + (((unsigned long)data[3] << 8) | data[4]);
                given = step == 1 ? 3 : 10;
                /* Round 1626b: a whole record and 3 bytes of the next. */
                if (step == 3 && first_record + 3 < have)
                    given = first_record + 3;
                if (step == 3)
                    cut_done = 1;
            }
            ib[0].BufferType = SECBUFFER_TOKEN;
            ib[0].cbBuffer = given;
            ib[0].pvBuffer = data;
            ib[1].BufferType = SECBUFFER_EMPTY;
            records("  given", data, given);
        }
        expiry.QuadPart = 0x1111;
        attrs = 0x5555;
        s = InitializeSecurityContextW(&cred, first ? NULL : &ctx, (wchar_t *)r->target, r->isc_flags, 0, 0,
                                       (first && !r->alpn) ? NULL : &id, 0, first ? &ctx : NULL, &od, &attrs, &expiry);
        printf("  ISC %lu: %08lX attrs %08lX expiry %016llX\n", step, s, attrs, (unsigned long long)expiry.QuadPart);
        if (!first || r->alpn)
            show_buffers("in", &id, data);
        show_buffers("out", &od, NULL);
        if (ob[0].pvBuffer && ob[0].cbBuffer) {
            records("  token", (unsigned char *)ob[0].pvBuffer, ob[0].cbBuffer);
            send_all(sock, ob[0].pvBuffer, ob[0].cbBuffer);
        }
        if (ob[1].pvBuffer && ob[1].cbBuffer)
            hex("  alert", ob[1].pvBuffer, ob[1].cbBuffer, 16);
        if (ob[0].pvBuffer)
            FreeContextBuffer(ob[0].pvBuffer);
        if (ob[1].pvBuffer)
            FreeContextBuffer(ob[1].pvBuffer);
        if (first) {
            first = 0;
            if (s != SEC_I_CONTINUE_NEEDED)
                break;
            {
                unsigned char out[512];
                PCCERT_CONTEXT remote = NULL;
                memset(out, 0, sizeof out);
                query(&ctx, SECPKG_ATTR_STREAM_SIZES, "early STREAM_SIZES", out);
                query(&ctx, SECPKG_ATTR_REMOTE_CERT_CONTEXT, "early REMOTE_CERT_CONTEXT", &remote);
                query(&ctx, SECPKG_ATTR_CONNECTION_INFO, "early CONNECTION_INFO", out);
            }
            have = receive(sock, data, 0, sizeof data, 1);
            continue;
        }
        for (i = 0; i < 2; i++)
            if (ib[i].BufferType == SECBUFFER_EXTRA)
                extra = ib[i].cbBuffer;
        if (s == SEC_E_INCOMPLETE_MESSAGE) {
            if (given < have)
                continue;
            have = receive(sock, data, have, sizeof data, 1);
            continue;
        }
        {
            /* What it left, and what it was not given. */
            unsigned long left = extra + (have - given);
            memmove(data, data + given - extra, left);
            have = left;
        }
        if (s == SEC_E_OK)
            break;
        if (s != SEC_I_CONTINUE_NEEDED && s != SEC_I_INCOMPLETE_CREDENTIALS)
            break;
        if (!have)
            have = receive(sock, data, 0, sizeof data, 1);
    }
    if (s == SEC_E_OK) {
        printf("  handshake done, %lu bytes left\n", have);
        attributes(&ctx, r->full);
        memset(&z, 0, sizeof z);
        if (QueryContextAttributesW(&ctx, SECPKG_ATTR_STREAM_SIZES, &z) == SEC_E_OK) {
            static unsigned char out[20000];
            const char *request = "GET / HTTP/1.0\r\n\r\n";
            unsigned long n = (unsigned long)strlen(request);
            SecBuffer b[4];
            SecBufferDesc d = {SECBUFFER_VERSION, 4, b};
            memset(b, 0, sizeof b);
            b[0].BufferType = SECBUFFER_STREAM_HEADER; b[0].cbBuffer = z.cbHeader; b[0].pvBuffer = out;
            b[1].BufferType = SECBUFFER_DATA; b[1].cbBuffer = n; b[1].pvBuffer = out + z.cbHeader;
            memcpy(out + z.cbHeader, request, n);
            b[2].BufferType = SECBUFFER_STREAM_TRAILER; b[2].cbBuffer = z.cbTrailer; b[2].pvBuffer = out + z.cbHeader + n;
            b[3].BufferType = SECBUFFER_EMPTY;
            s = EncryptMessage(&ctx, 0, &d, 0);
            printf("  EncryptMessage request %08lX\n", s);
            show_buffers("buffers", &d, out);
            if (s == SEC_E_OK) {
                unsigned long total = b[0].cbBuffer + b[1].cbBuffer + b[2].cbBuffer;
                records("  record", out, total);
                send_all(sock, out, total);
                have = receive(sock, data, have, sizeof data, 0);
                records("  reply", data, have);
                decrypt_all(&cred, &ctx, data, have, have > 3 ? 3 : 0);
            }
            if (r->full)
                encrypt_cases(&ctx, &z);
        }
        {
            DWORD type = SCHANNEL_SHUTDOWN;
            SecBuffer b[1], ob[1];
            SecBufferDesc d = {SECBUFFER_VERSION, 1, b}, od = {SECBUFFER_VERSION, 1, ob};
            b[0].BufferType = SECBUFFER_TOKEN; b[0].cbBuffer = sizeof type; b[0].pvBuffer = &type;
            s = ApplyControlToken(&ctx, &d);
            printf("  ApplyControlToken SHUTDOWN %08lX\n", s);
            memset(ob, 0, sizeof ob);
            ob[0].BufferType = SECBUFFER_TOKEN;
            s = InitializeSecurityContextW(&cred, &ctx, (wchar_t *)r->target, r->isc_flags, 0, 0, NULL, 0, NULL, &od, &attrs, NULL);
            printf("  ISC shutdown %08lX attrs %08lX\n", s, attrs);
            show_buffers("out", &od, NULL);
            if (ob[0].pvBuffer) {
                records("  token", (unsigned char *)ob[0].pvBuffer, ob[0].cbBuffer);
                FreeContextBuffer(ob[0].pvBuffer);
            }
            s = InitializeSecurityContextW(&cred, &ctx, (wchar_t *)r->target, r->isc_flags, 0, 0, NULL, 0, NULL, &od, &attrs, NULL);
            printf("  ISC after shutdown %08lX\n", s);
            if (ob[0].pvBuffer)
                FreeContextBuffer(ob[0].pvBuffer);
            {
                unsigned char tiny[64];
                SecBuffer eb[4];
                SecBufferDesc ed = {SECBUFFER_VERSION, 4, eb};
                memset(eb, 0, sizeof eb);
                eb[0].BufferType = SECBUFFER_STREAM_HEADER; eb[0].cbBuffer = z.cbHeader; eb[0].pvBuffer = tiny;
                eb[1].BufferType = SECBUFFER_DATA; eb[1].cbBuffer = 1; eb[1].pvBuffer = tiny + z.cbHeader;
                eb[2].BufferType = SECBUFFER_STREAM_TRAILER; eb[2].cbBuffer = z.cbTrailer; eb[2].pvBuffer = tiny + z.cbHeader + 1;
                eb[3].BufferType = SECBUFFER_EMPTY;
                s = EncryptMessage(&ctx, 0, &ed, 0);
                printf("  EncryptMessage after shutdown %08lX\n", s);
            }
        }
    }
    printf("  DeleteSecurityContext %08lX\n", first ? 0 : DeleteSecurityContext(&ctx));
    {
        unsigned char out[64];
        printf("  after delete: QueryContextAttributesW %08lX\n", QueryContextAttributesW(&ctx, SECPKG_ATTR_STREAM_SIZES, out));
    }
    FreeCredentialsHandle(&cred);
    closesocket(sock);
}

/* Round 1625: a certificate context's properties, as X509Certificate2
 * reads them (Thumbprint, HasPrivateKey, FriendlyName): every id from 1 to
 * 130 asked of a fresh context (size asked, then the bytes), the ids it
 * enumerates before and after, FriendlyName set and removed. */
static void enum_props(PCCERT_CONTEXT c, const char *label)
{
    DWORD id = 0;
    printf("  %s:", label);
    while ((id = CertEnumCertificateContextProperties(c, id)) != 0)
        printf(" %lu", id);
    printf("\n");
}

static void properties(const char *folder, const char *file)
{
    char path[MAX_PATH];
    BYTE data[4096], out[4096];
    DWORD size = 0, id;
    FILE *f;
    PCCERT_CONTEXT c;
    printf("== properties %s\n", file);
    sprintf(path, "%s\\%s", folder, file);
    f = fopen(path, "rb");
    if (!f) {
        printf("cannot read %s\n", path);
        return;
    }
    size = (DWORD)fread(data, 1, sizeof data, f);
    fclose(f);
    c = CertCreateCertificateContext(X509_ASN_ENCODING, data, size);
    enum_props(c, "before");
    for (id = 1; id <= 130; id++) {
        DWORD n = 0, m;
        BOOL ok;
        SetLastError(0xDEAD);
        ok = CertGetCertificateContextProperty(c, id, NULL, &n);
        if (!ok) {
            DWORD e = GetLastError();
            if (e != CRYPT_E_NOT_FOUND)
                printf("  %lu: size query %d error %08lX\n", id, ok, e);
            continue;
        }
        m = n > 1 ? n - 1 : 0;
        SetLastError(0xDEAD);
        ok = CertGetCertificateContextProperty(c, id, out, &m);
        printf("  %lu: size %lu short %d error %08lX size %lu\n", id, n, ok, GetLastError(), m);
        m = sizeof out;
        ok = CertGetCertificateContextProperty(c, id, out, &m);
        printf("  %lu: get %d size %lu", id, ok, m);
        hex("", out, m, 40);
        fflush(stdout);
    }
    enum_props(c, "after");
    {
        CRYPT_DATA_BLOB blob = {18, (BYTE *)L"Friendly"};
        DWORD n = sizeof out;
        printf("  set FRIENDLY_NAME %d\n", CertSetCertificateContextProperty(c, CERT_FRIENDLY_NAME_PROP_ID, 0, &blob));
        printf("  get FRIENDLY_NAME %d size %lu '%ls'\n", CertGetCertificateContextProperty(c, CERT_FRIENDLY_NAME_PROP_ID, out, &n), n, (wchar_t *)out);
        enum_props(c, "with a name");
        printf("  remove FRIENDLY_NAME %d\n", CertSetCertificateContextProperty(c, CERT_FRIENDLY_NAME_PROP_ID, 0, NULL));
        n = sizeof out;
        SetLastError(0xDEAD);
        printf("  get FRIENDLY_NAME %d error %08lX\n", CertGetCertificateContextProperty(c, CERT_FRIENDLY_NAME_PROP_ID, out, &n), GetLastError());
        SetLastError(0xDEAD);
        printf("  set SHA1_HASH bad size %d error %08lX\n", CertSetCertificateContextProperty(c, CERT_SHA1_HASH_PROP_ID, 0, &blob), GetLastError());
        n = sizeof out;
        CertGetCertificateContextProperty(c, CERT_SHA1_HASH_PROP_ID, out, &n);
        hex("  SHA1_HASH after", out, n, 40);
    }
    fflush(stdout);
    SetLastError(0xDEAD);
    __try {
        BOOL ok = CertGetCertificateContextProperty(NULL, 3, out, &size);
        printf("  NULL context: %d error %08lX\n", ok, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("  NULL context: exception %08lX\n", GetExceptionCode());
    }
    CertFreeCertificateContext(c);
}

int main(int argc, char **argv)
{
    WSADATA wsa;
    static const struct run runs[] = {
        {"net13", 44330, 1, NET_FLAGS, ISC_NET, 1, 1, L"localhost"},
        {"net12", 44333, 1, NET_FLAGS, ISC_NET, 1, 1, L"localhost"},
        {"aes128-13", 44331, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"chacha13", 44332, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"aes128-12", 44334, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"chacha12", 44335, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"leafonly13", 44336, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"old13", 44330, 0, SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS, ISC_NET, 0, 0, L"localhost"},
        {"auto13", 44330, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET, 0, 0, L"localhost"},
        {"auto12", 44333, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET, 0, 0, L"localhost"},
        {"ctxmanual13", 44330, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET | ISC_REQ_MANUAL_CRED_VALIDATION, 0, 0, L"localhost"},
        {"notarget13", 44330, 1, NET_FLAGS, ISC_NET, 0, 0, NULL},
        /* Round 1626c: the key exchange groups, an RSA server, ALPN the server does not do. */
        {"x25519-13", 44337, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"x25519-12", 44338, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"p256-12", 44339, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"rsa13", 44340, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"rsa12", 44341, 1, NET_FLAGS, ISC_NET, 0, 0, L"localhost"},
        {"noalpn-server13", 44342, 1, NET_FLAGS, ISC_NET, 1, 0, L"localhost"},
    };
    unsigned i;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    printf("pointer size %u\n", (unsigned)sizeof(void *));
    sizes();
    packages();
    acquire();
    for (i = 0; i < sizeof(runs) / sizeof(runs[0]); i++) {
        handshake(&runs[i]);
        fflush(stdout);
    }
    if (argc > 1) {
        properties(argv[1], "server.der");
        /* Round 1625c: an RSA certificate with a serial number that reads
         * differently from each end. */
        properties(argv[1], "rsa.der");
    }
    /* Round 1654: which Finished message tls-unique is (the servers on
     * 44343 and 44344 print their handshake messages with -msg), and the
     * alert of a failed automatic validation without ISC_REQ_EXTENDED_ERROR
     * or without an ALERT buffer. */
    {
        static const struct run r1654[] = {
            {"r1654-unique13", 44343, 1, NET_FLAGS, ISC_NET, 0, 1, L"localhost"},
            {"r1654-unique12", 44344, 1, NET_FLAGS, ISC_NET, 0, 1, L"localhost"},
            {"r1654-unique12-aes128", 44345, 1, NET_FLAGS, ISC_NET, 0, 1, L"localhost"},
            {"r1654-auto12-noext", 44333, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET & ~ISC_REQ_EXTENDED_ERROR, 0, 0, L"localhost"},
            {"r1654-auto13-noext", 44330, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET & ~ISC_REQ_EXTENDED_ERROR, 0, 0, L"localhost"},
            {"r1654-auto12-noalert", 44333, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET, 0, 0, L"localhost", 1},
            {"r1654-auto13-noalert", 44330, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET, 0, 0, L"localhost", 1},
            {"r1654-auto12-noext-noalert", 44333, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET & ~ISC_REQ_EXTENDED_ERROR, 0, 0, L"localhost", 1},
            {"r1654-name12", 44333, 1, SCH_CRED_NO_DEFAULT_CREDS, ISC_NET, 0, 0, L"otw.example", 0},
        };
        for (i = 0; i < sizeof(r1654) / sizeof(r1654[0]); i++) {
            handshake(&r1654[i]);
            fflush(stdout);
        }
    }
    printf("== done\n");
    return 0;
}
