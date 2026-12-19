/* auth1005.cpp's TLS server and the server's side of NTLM's keys
 * (#1021, #1023, #1024): a connection that is a plain socket or TLS
 * (SChannel, TLS 1.2, a self-signed certificate made at start), and
 * the server's SPNEGO mechListMIC for a user whose password it knows.
 *
 * Certificates (`tls_cert`): 0 CN=localhost, valid now; 1 CN=localhost,
 * expired in 2021. `tls_mutual` asks the client for a certificate.
 */
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A00000C
#define SECURITY_WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <wincrypt.h>
#include <security.h>
#include <schannel.h>
#include <bcrypt.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void out(const char *format, ...);
DWORD WINAPI serve_conn(LPVOID param);

unsigned short tls_port;
int tls_cert;
int tls_mutual;

typedef struct conn {
    SOCKET s;
    int tls;
    CtxtHandle ctx;
    SecPkgContext_StreamSizes sizes;
    char in[40000];
    int in_n;
    char plain[40000];
    int plain_n;
} conn;

static CredHandle creds[2];
static int have_creds[2];
static PCCERT_CONTEXT certs[2];

conn *conn_new(SOCKET s, int tls)
{
    conn *c = (conn *)calloc(1, sizeof(conn));
    c->s = s;
    c->tls = tls;
    return c;
}

void conn_close(conn *c)
{
    if (c->tls) DeleteSecurityContext(&c->ctx);
    closesocket(c->s);
    free(c);
}

static int tls_handshake(conn *c, long id)
{
    int first = 1;
    int which = tls_cert;
    ULONG want = ASC_REQ_ALLOCATE_MEMORY | ASC_REQ_STREAM | ASC_REQ_CONFIDENTIALITY | ASC_REQ_REPLAY_DETECT | ASC_REQ_SEQUENCE_DETECT;
    if (tls_mutual) want |= ASC_REQ_MUTUAL_AUTH;
    if (!have_creds[which]) {
        out("> t%ld no credentials\n", id);
        return -1;
    }
    c->in_n = 0;
    for (;;) {
        int got = recv(c->s, c->in + c->in_n, (int)sizeof c->in - c->in_n, 0);
        if (got <= 0) {
            out("> t%ld handshake: the client closed\n", id);
            return -1;
        }
        c->in_n += got;
        for (;;) {
            SecBuffer in[2], o[1];
            SecBufferDesc in_desc = {SECBUFFER_VERSION, 2, in}, out_desc = {SECBUFFER_VERSION, 1, o};
            ULONG attrs = 0;
            TimeStamp ts;
            SECURITY_STATUS st;
            in[0].BufferType = SECBUFFER_TOKEN; in[0].cbBuffer = c->in_n; in[0].pvBuffer = c->in;
            in[1].BufferType = SECBUFFER_EMPTY; in[1].cbBuffer = 0; in[1].pvBuffer = NULL;
            o[0].BufferType = SECBUFFER_TOKEN; o[0].cbBuffer = 0; o[0].pvBuffer = NULL;
            st = AcceptSecurityContext(&creds[which], first ? NULL : &c->ctx, &in_desc, want, 0, &c->ctx, &out_desc, &attrs, &ts);
            if (st == SEC_E_INCOMPLETE_MESSAGE)
                break;
            first = 0;
            if (o[0].cbBuffer && o[0].pvBuffer) {
                send(c->s, (const char *)o[0].pvBuffer, o[0].cbBuffer, 0);
                FreeContextBuffer(o[0].pvBuffer);
            }
            if (in[1].BufferType == SECBUFFER_EXTRA && in[1].cbBuffer) {
                memmove(c->in, c->in + c->in_n - in[1].cbBuffer, in[1].cbBuffer);
                c->in_n = in[1].cbBuffer;
            } else {
                c->in_n = 0;
            }
            if (st == SEC_E_OK) {
                QueryContextAttributesW(&c->ctx, SECPKG_ATTR_STREAM_SIZES, &c->sizes);
                out("> t%ld handshake done\n", id);
                return 0;
            }
            if (st != SEC_I_CONTINUE_NEEDED) {
                out("> t%ld handshake failed 0x%08lx\n", id, (unsigned long)st);
                return -1;
            }
            if (!c->in_n)
                break;
        }
    }
}

int conn_recv(conn *c, char *buffer, int n)
{
    if (!c->tls)
        return recv(c->s, buffer, n, 0);
    for (;;) {
        if (c->plain_n) {
            int k = n < c->plain_n ? n : c->plain_n;
            memcpy(buffer, c->plain, k);
            memmove(c->plain, c->plain + k, c->plain_n - k);
            c->plain_n -= k;
            return k;
        }
        if (c->in_n) {
            SecBuffer b[4];
            SecBufferDesc d = {SECBUFFER_VERSION, 4, b};
            SECURITY_STATUS st;
            int i;
            b[0].BufferType = SECBUFFER_DATA; b[0].cbBuffer = c->in_n; b[0].pvBuffer = c->in;
            for (i = 1; i < 4; i++) { b[i].BufferType = SECBUFFER_EMPTY; b[i].cbBuffer = 0; b[i].pvBuffer = NULL; }
            st = DecryptMessage(&c->ctx, &d, 0, NULL);
            if (st == SEC_E_OK) {
                char *extra = NULL;
                int extra_n = 0;
                for (i = 0; i < 4; i++) {
                    if (b[i].BufferType == SECBUFFER_DATA && b[i].cbBuffer && c->plain_n + (int)b[i].cbBuffer <= (int)sizeof c->plain) {
                        memcpy(c->plain + c->plain_n, b[i].pvBuffer, b[i].cbBuffer);
                        c->plain_n += b[i].cbBuffer;
                    }
                    if (b[i].BufferType == SECBUFFER_EXTRA) {
                        extra = (char *)b[i].pvBuffer;
                        extra_n = b[i].cbBuffer;
                    }
                }
                if (extra_n) memmove(c->in, extra, extra_n);
                c->in_n = extra_n;
                continue;
            }
            if (st == SEC_I_CONTEXT_EXPIRED)
                return 0;
            if (st != SEC_E_INCOMPLETE_MESSAGE) {
                out("> tls decrypt 0x%08lx\n", (unsigned long)st);
                return -1;
            }
        }
        {
            int got = recv(c->s, c->in + c->in_n, (int)sizeof c->in - c->in_n, 0);
            if (got <= 0) return got;
            c->in_n += got;
        }
    }
}

int conn_send(conn *c, const char *data, int n)
{
    if (!c->tls)
        return send(c->s, data, n, 0);
    while (n > 0) {
        int k = n < (int)c->sizes.cbMaximumMessage ? n : (int)c->sizes.cbMaximumMessage;
        int total = c->sizes.cbHeader + k + c->sizes.cbTrailer;
        char *message = (char *)malloc(total);
        SecBuffer b[4];
        SecBufferDesc d = {SECBUFFER_VERSION, 4, b};
        memcpy(message + c->sizes.cbHeader, data, k);
        b[0].BufferType = SECBUFFER_STREAM_HEADER; b[0].cbBuffer = c->sizes.cbHeader; b[0].pvBuffer = message;
        b[1].BufferType = SECBUFFER_DATA; b[1].cbBuffer = k; b[1].pvBuffer = message + c->sizes.cbHeader;
        b[2].BufferType = SECBUFFER_STREAM_TRAILER; b[2].cbBuffer = c->sizes.cbTrailer; b[2].pvBuffer = message + c->sizes.cbHeader + k;
        b[3].BufferType = SECBUFFER_EMPTY; b[3].cbBuffer = 0; b[3].pvBuffer = NULL;
        if (EncryptMessage(&c->ctx, 0, &d, 0) != SEC_E_OK) {
            free(message);
            return -1;
        }
        send(c->s, message, b[0].cbBuffer + b[1].cbBuffer + b[2].cbBuffer, 0);
        free(message);
        data += k;
        n -= k;
    }
    return 0;
}

static const char b64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static void print_base64(const char *label, const unsigned char *data, int length)
{
    char *text = (char *)malloc(length * 4 / 3 + 8);
    int i, j = 0;
    for (i = 0; i < length; i += 3) {
        unsigned v = data[i] << 16 | (i + 1 < length ? data[i + 1] << 8 : 0) | (i + 2 < length ? data[i + 2] : 0);
        text[j++] = b64[v >> 18 & 63];
        text[j++] = b64[v >> 12 & 63];
        text[j++] = i + 1 < length ? b64[v >> 6 & 63] : '=';
        text[j++] = i + 2 < length ? b64[v & 63] : '=';
    }
    text[j] = 0;
    out("%s %s\n", label, text);
    free(text);
}

int base64_decode(const char *text, unsigned char *data, int room)
{
    int n = 0, bits = 0;
    unsigned v = 0;
    for (; *text && *text != '\r' && *text != '\n'; text++) {
        const char *at = strchr(b64, *text);
        if (*text == '=' || !at) break;
        v = v << 6 | (unsigned)(at - b64);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            if (n < room) data[n++] = (unsigned char)(v >> bits);
        }
    }
    return n;
}

static PCCERT_CONTEXT make_cert(int which)
{
    wchar_t container[64];
    HCRYPTPROV prov = 0;
    HCRYPTKEY key = 0;
    BYTE name[256];
    DWORD name_n = sizeof name;
    CERT_NAME_BLOB subject;
    CRYPT_KEY_PROV_INFO info;
    CRYPT_ALGORITHM_IDENTIFIER alg;
    SYSTEMTIME start, end;
    PCCERT_CONTEXT cert;
    swprintf(container, 64, L"otw1021-%lu-%d", GetCurrentProcessId(), which);
    if (!CryptAcquireContextW(&prov, container, MS_ENH_RSA_AES_PROV_W, PROV_RSA_AES, CRYPT_NEWKEYSET) &&
        !CryptAcquireContextW(&prov, container, MS_ENH_RSA_AES_PROV_W, PROV_RSA_AES, 0)) {
        out("cert%d acquire failed %lu\n", which, GetLastError());
        return NULL;
    }
    if (!CryptGenKey(prov, AT_KEYEXCHANGE, (2048 << 16) | CRYPT_EXPORTABLE, &key)) {
        out("cert%d key failed %lu\n", which, GetLastError());
        return NULL;
    }
    CryptDestroyKey(key);
    if (!CertStrToNameW(X509_ASN_ENCODING, L"CN=localhost", CERT_X500_NAME_STR, NULL, name, &name_n, NULL)) {
        out("cert%d name failed %lu\n", which, GetLastError());
        return NULL;
    }
    subject.cbData = name_n;
    subject.pbData = name;
    memset(&info, 0, sizeof info);
    info.pwszContainerName = container;
    info.pwszProvName = (LPWSTR)MS_ENH_RSA_AES_PROV_W;
    info.dwProvType = PROV_RSA_AES;
    info.dwKeySpec = AT_KEYEXCHANGE;
    memset(&alg, 0, sizeof alg);
    alg.pszObjId = (LPSTR)szOID_RSA_SHA256RSA;
    GetSystemTime(&start);
    end = start;
    if (which == 1) {
        start.wYear = 2020;
        end.wYear = 2021;
    } else {
        start.wYear -= 1;
        end.wYear += 1;
    }
    cert = CertCreateSelfSignCertificate(prov, &subject, 0, &info, &alg, &start, &end, NULL);
    if (!cert) {
        out("cert%d failed %lu\n", which, GetLastError());
        return NULL;
    }
    {
        char label[16];
        sprintf(label, "cert%d", which);
        print_base64(label, cert->pbCertEncoded, cert->cbCertEncoded);
    }
    return cert;
}

static DWORD WINAPI tls_listen(LPVOID param)
{
    SOCKET l = (SOCKET)param;
    static volatile LONG count;
    for (;;) {
        SOCKET s = accept(l, NULL, NULL);
        long id;
        conn *c;
        if (s == INVALID_SOCKET) return 0;
        id = InterlockedIncrement(&count);
        c = conn_new(s, 1);
        out("> t%ld accepted (certificate %d, mutual %d)\n", id, tls_cert, tls_mutual);
        if (tls_handshake(c, id)) {
            conn_close(c);
            continue;
        }
        CloseHandle(CreateThread(NULL, 0, serve_conn, c, 0, NULL));
    }
}

/* Make the certificates and listen for TLS (on 127.0.0.1 only when
 * `loopback_only`). */
void start_tls_server(int loopback_only)
{
    SOCKET l;
    struct sockaddr_in a;
    int alen = sizeof a, i;
    for (i = 0; i < 2; i++) {
        SCHANNEL_CRED sc;
        TimeStamp ts;
        SECURITY_STATUS st;
        certs[i] = make_cert(i);
        if (!certs[i]) continue;
        memset(&sc, 0, sizeof sc);
        sc.dwVersion = SCHANNEL_CRED_VERSION;
        sc.cCreds = 1;
        sc.paCred = &certs[i];
        sc.grbitEnabledProtocols = SP_PROT_TLS1_2_SERVER;
        st = AcquireCredentialsHandleW(NULL, (LPWSTR)UNISP_NAME_W, SECPKG_CRED_INBOUND, NULL, &sc, NULL, NULL, &creds[i], &ts);
        if (st != SEC_E_OK) {
            out("cert%d credentials failed 0x%08lx\n", i, (unsigned long)st);
            continue;
        }
        have_creds[i] = 1;
    }
    l = socket(AF_INET, SOCK_STREAM, 0);
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(loopback_only ? INADDR_LOOPBACK : INADDR_ANY);
    bind(l, (struct sockaddr *)&a, sizeof a);
    listen(l, 16);
    getsockname(l, (struct sockaddr *)&a, &alen);
    tls_port = ntohs(a.sin_port);
    CloseHandle(CreateThread(NULL, 0, tls_listen, (LPVOID)l, 0, NULL));
}

/* ── The server's mechListMIC (#1024) ── */

static void hash(BCRYPT_ALG_HANDLE alg, const unsigned char *key, int key_n, const unsigned char *data, int n, unsigned char *digest, int digest_n)
{
    BCryptHash(alg, (PUCHAR)key, key_n, (PUCHAR)data, n, digest, digest_n);
}

static void hmac_md5(const unsigned char *key, int key_n, const unsigned char *data, int n, unsigned char digest[16])
{
    hash(BCRYPT_HMAC_MD5_ALG_HANDLE, key, key_n, data, n, digest, 16);
}

static void rc4(const unsigned char *key, int key_n, unsigned char *data, int n)
{
    unsigned char s[256], t;
    int i, j = 0, k;
    for (i = 0; i < 256; i++) s[i] = (unsigned char)i;
    for (i = 0; i < 256; i++) {
        j = (j + s[i] + key[i % key_n]) & 255;
        t = s[i]; s[i] = s[j]; s[j] = t;
    }
    i = j = 0;
    for (k = 0; k < n; k++) {
        i = (i + 1) & 255;
        j = (j + s[i]) & 255;
        t = s[i]; s[i] = s[j]; s[j] = t;
        data[k] ^= s[(s[i] + s[j]) & 255];
    }
}

static int field(const unsigned char *m, int m_n, int at, const unsigned char **value)
{
    int length = m[at] | m[at + 1] << 8;
    int offset = m[at + 4] | m[at + 5] << 8 | m[at + 6] << 16 | m[at + 7] << 24;
    if (offset + length > m_n) return -1;
    *value = m + offset;
    return length;
}

/* The DER element at `p`: its content and length; NULL past `end`. */
static const unsigned char *element(const unsigned char *p, const unsigned char *end, int *tag, int *length)
{
    int n;
    if (p + 2 > end) return NULL;
    *tag = p[0];
    n = p[1];
    p += 2;
    if (n == 0x81) { n = p[0]; p += 1; }
    else if (n == 0x82) { n = p[0] << 8 | p[1]; p += 2; }
    if (p + n > end) return NULL;
    *length = n;
    return p;
}

/* The mechTypes Windows sends (NTLM, MS-KRB5, KRB5, NEGOEX), as DER. */
static const unsigned char mech_types[] = {
    0x30, 0x2e, 0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x0a, 0x06, 0x09, 0x2a, 0x86, 0x48,
    0x82, 0xf7, 0x12, 0x01, 0x02, 0x02, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02, 0x06, 0x0a,
    0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x1e};

/* The server's mechListMIC answering the client's NegTokenResp `token`
 * (its AUTHENTICATE message), for `password`: 0 when it is not one. */
int server_mic(const unsigned char *token, int token_n, const wchar_t *password, unsigned char mic[16])
{
    const unsigned char *end = token + token_n, *p, *seq_end, *m = NULL, *nt, *user, *domain, *key;
    int tag, n, m_n = 0, nt_n, user_n, domain_n, key_n, i;
    unsigned char nt_hash[16], ntowf[16], base[16], exported[16], sign[16], seal[16], digest[16], buffer[600];
    unsigned flags;
    p = element(token, end, &tag, &n);
    if (!p || tag != 0xa1) return 0;
    p = element(p, end, &tag, &n);
    if (!p || tag != 0x30) return 0;
    seq_end = p + n;
    while (p < seq_end) {
        int inner_tag, inner_n;
        const unsigned char *content = element(p, seq_end, &tag, &n), *inner;
        if (!content) return 0;
        inner = element(content, content + n, &inner_tag, &inner_n);
        if (tag == 0xa2 && inner && inner_tag == 0x04) {
            m = inner;
            m_n = inner_n;
        }
        p = content + n;
    }
    if (!m || m_n < 88) return 0;
    nt_n = field(m, m_n, 20, &nt);
    domain_n = field(m, m_n, 28, &domain);
    user_n = field(m, m_n, 36, &user);
    key_n = field(m, m_n, 52, &key);
    flags = m[60] | m[61] << 8 | m[62] << 16 | (unsigned)m[63] << 24;
    if (nt_n < 16 || user_n < 0 || domain_n < 0 || user_n + domain_n > (int)sizeof buffer) return 0;
    hash(BCRYPT_MD4_ALG_HANDLE, NULL, 0, (const unsigned char *)password, (int)wcslen(password) * 2, nt_hash, 16);
    for (i = 0; i < user_n; i++) {
        unsigned char ch = user[i];
        buffer[i] = (i % 2 == 0 && ch >= 'a' && ch <= 'z') ? (unsigned char)(ch - 32) : ch;
    }
    memcpy(buffer + user_n, domain, domain_n);
    hmac_md5(nt_hash, 16, buffer, user_n + domain_n, ntowf);
    hmac_md5(ntowf, 16, nt, 16, base);
    memcpy(exported, base, 16);
    if ((flags & 0x40000000) && key_n == 16) {
        memcpy(exported, key, 16);
        rc4(base, 16, exported, 16);
    }
    {
        static const char sign_magic[] = "session key to server-to-client signing key magic constant";
        static const char seal_magic[] = "session key to server-to-client sealing key magic constant";
        int seal_n = (flags & 0x20000000) ? 16 : (flags & 0x80000000) ? 7 : 5;
        memcpy(buffer, exported, 16);
        memcpy(buffer + 16, sign_magic, sizeof sign_magic);
        hash(BCRYPT_MD5_ALG_HANDLE, NULL, 0, buffer, 16 + (int)sizeof sign_magic, sign, 16);
        memcpy(buffer, exported, seal_n);
        memcpy(buffer + seal_n, seal_magic, sizeof seal_magic);
        hash(BCRYPT_MD5_ALG_HANDLE, NULL, 0, buffer, seal_n + (int)sizeof seal_magic, seal, 16);
    }
    memset(buffer, 0, 4);
    memcpy(buffer + 4, mech_types, sizeof mech_types);
    hmac_md5(sign, 16, buffer, 4 + (int)sizeof mech_types, digest);
    if (flags & 0x40000000) rc4(seal, 16, digest, 8);
    memset(mic, 0, 16);
    mic[0] = 1;
    memcpy(mic + 4, digest, 8);
    return 1;
}
