/* Which output buffer SChannel's first InitializeSecurityContext call
 * puts its ClientHello in (#1967): libcurl (OBS Studio) gives one
 * SECBUFFER_EMPTY buffer with no memory and ISC_REQ_ALLOCATE_MEMORY.
 *
 * For each shape of the output SecBufferDesc, prints the status and, per
 * buffer, its type, whether it has a size and memory, and the token's
 * first byte (0x16: a handshake record).
 *
 * Built 32- and 64-bit: cl /nologo /W3 isc1967.c secur32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define SECURITY_WIN32
#include <windows.h>
#include <security.h>
#include <schannel.h>
#include <stdio.h>

#define CURL_FLAGS (ISC_REQ_SEQUENCE_DETECT | ISC_REQ_REPLAY_DETECT | ISC_REQ_CONFIDENTIALITY | ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM)

static CredHandle cred;
static unsigned char memory[4][8192];

static void shape(const char *name, int count, const unsigned long *types, int sized, unsigned long flags)
{
    CtxtHandle ctx;
    SecBuffer b[4];
    SecBufferDesc desc;
    unsigned long attrs = 0;
    SECURITY_STATUS st;
    int i;
    for (i = 0; i < count; i++) {
        b[i].BufferType = types[i];
        b[i].cbBuffer = sized ? sizeof memory[i] : 0;
        b[i].pvBuffer = sized ? memory[i] : NULL;
    }
    desc.ulVersion = SECBUFFER_VERSION;
    desc.cBuffers = count;
    desc.pBuffers = count ? b : NULL;
    st = InitializeSecurityContextA(&cred, NULL, "localhost", flags, 0, 0, NULL, 0, &ctx, &desc, &attrs, NULL);
    printf("isc %s status=0x%08lx attrs_alloc=%d", name, st, (attrs & ISC_RET_ALLOCATED_MEMORY) ? 1 : 0);
    for (i = 0; i < count; i++) {
        unsigned char first = (b[i].pvBuffer && b[i].cbBuffer) ? *(unsigned char *)b[i].pvBuffer : 0;
        printf(" [%d]type=%lu sized=%d mem=%s first=0x%02x", i, b[i].BufferType, b[i].cbBuffer ? 1 : 0,
               !b[i].pvBuffer ? "null" : (b[i].pvBuffer == memory[i] ? "own" : "given"), first);
        if (b[i].pvBuffer && b[i].pvBuffer != memory[i])
            FreeContextBuffer(b[i].pvBuffer);
    }
    printf("\n");
    if (st == SEC_I_CONTINUE_NEEDED || st == SEC_E_OK)
        DeleteSecurityContext(&ctx);
}

int main(void)
{
    SCHANNEL_CRED sc;
    TimeStamp expiry;
    SECURITY_STATUS st;
    static const unsigned long empty[] = {SECBUFFER_EMPTY};
    static const unsigned long token[] = {SECBUFFER_TOKEN};
    static const unsigned long step2[] = {SECBUFFER_TOKEN, SECBUFFER_ALERT, SECBUFFER_EMPTY};
    static const unsigned long empty_token[] = {SECBUFFER_EMPTY, SECBUFFER_TOKEN};
    static const unsigned long empty_empty[] = {SECBUFFER_EMPTY, SECBUFFER_EMPTY};
    static const unsigned long alert_empty[] = {SECBUFFER_ALERT, SECBUFFER_EMPTY};
    static const unsigned long data[] = {SECBUFFER_DATA};

    ZeroMemory(&sc, sizeof sc);
    sc.dwVersion = SCHANNEL_CRED_VERSION;
    sc.dwFlags = SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS;
    st = AcquireCredentialsHandleA(NULL, UNISP_NAME_A, SECPKG_CRED_OUTBOUND, NULL, &sc, NULL, NULL, &cred, &expiry);
    printf("acquire status=0x%08lx\n", st);
    if (st != SEC_E_OK)
        return 1;
    shape("empty-alloc", 1, empty, 0, CURL_FLAGS);
    shape("token-alloc", 1, token, 0, CURL_FLAGS);
    shape("empty-empty-alloc", 2, empty_empty, 0, CURL_FLAGS);
    shape("empty-token-alloc", 2, empty_token, 0, CURL_FLAGS);
    shape("alert-empty-alloc", 2, alert_empty, 0, CURL_FLAGS);
    shape("token-alert-empty-alloc", 3, step2, 0, CURL_FLAGS);
    shape("data-alloc", 1, data, 0, CURL_FLAGS);
    shape("none-alloc", 0, empty, 0, CURL_FLAGS);
    shape("empty-own", 1, empty, 1, CURL_FLAGS & ~ISC_REQ_ALLOCATE_MEMORY);
    shape("token-own", 1, token, 1, CURL_FLAGS & ~ISC_REQ_ALLOCATE_MEMORY);
    shape("empty-null-noalloc", 1, empty, 0, CURL_FLAGS & ~ISC_REQ_ALLOCATE_MEMORY);
    FreeCredentialsHandle(&cred);
    printf("done\n");
    return 0;
}
