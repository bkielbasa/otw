/* What Windows answers for getsockopt and setsockopt (#2610):
 *
 * - bad-*: invalid socket handles and NULL/short buffers.
 * - timeo-*: SO_SNDTIMEO and SO_RCVTIMEO defaults, values, buffer/length
 *   edge cases, and WSADuplicateSocket preservation.
 * - unk-*: unknown levels and unknown optnames on SOL_SOCKET, IPPROTO_IP,
 *   IPPROTO_TCP, IPPROTO_UDP and IPPROTO_IPV6 across IPv4/IPv6 TCP/UDP
 *   and AF_UNIX sockets, and what happens to *optval and *optlen.
 * - get-*: initial getsockopt (len=4 and len=1) across standard options
 *   on SOL_SOCKET, IPPROTO_TCP, IPPROTO_IP, IPPROTO_IPV6 and IPPROTO_UDP.
 * - rt-*: setsockopt + getsockopt round-trips and state-dependent options
 *   (SO_ACCEPTCONN, SO_MAX_MSG_SIZE, SO_PROTOCOL_INFOA/W).
 *
 * cl /nologo /W3 sockopt2610.c ws2_32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WINSOCK_DEPRECATED_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <mswsock.h>
#include <windows.h>
#include <excpt.h>
#include <stdio.h>
#include <string.h>

#ifndef AF_UNIX
#define AF_UNIX 1
#endif

static int safe_getsockopt(SOCKET s, int level, int optname, char *optval, int *optlen, DWORD *seh_out, int *wsa_out)
{
    volatile int ret = -99;
    volatile DWORD seh = 0;
    volatile int wsa = 0;
    WSASetLastError(0);
    __try {
        ret = getsockopt(s, level, optname, optval, optlen);
        wsa = (ret == 0) ? 0 : WSAGetLastError();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        seh = GetExceptionCode();
    }
    *seh_out = seh;
    *wsa_out = wsa;
    WSASetLastError(0);
    return ret;
}

static int safe_setsockopt(SOCKET s, int level, int optname, const char *optval, int optlen, DWORD *seh_out, int *wsa_out)
{
    volatile int ret = -99;
    volatile DWORD seh = 0;
    volatile int wsa = 0;
    WSASetLastError(0);
    __try {
        ret = setsockopt(s, level, optname, optval, optlen);
        wsa = (ret == 0) ? 0 : WSAGetLastError();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        seh = GetExceptionCode();
    }
    *seh_out = seh;
    *wsa_out = wsa;
    WSASetLastError(0);
    return ret;
}

static void print_hex(const unsigned char *buf, int n)
{
    int i;
    for (i = 0; i < n; i++) printf("%02x", buf[i]);
}

static void probe_get_raw(const char *tag, SOCKET s, int level, int optname, int use_buf, int use_len, int init_len)
{
    unsigned char buf[8];
    int len = init_len;
    DWORD seh = 0;
    int wsa = 0;
    int ret;
    memset(buf, 0xCC, sizeof buf);
    ret = safe_getsockopt(
        s, level, optname,
        use_buf ? (char *)buf : NULL,
        use_len ? &len : NULL,
        &seh, &wsa
    );
    printf("%s ret=%d wsa=%d seh=0x%lx len=%d raw=", tag, ret, wsa, (unsigned long)seh, len);
    print_hex(buf, 8);
    printf("\n");
}

static void probe_set_raw(const char *tag, SOCKET s, int level, int optname, const unsigned char *in_buf, int optlen)
{
    DWORD seh = 0;
    int wsa = 0;
    int ret = safe_setsockopt(s, level, optname, (const char *)in_buf, optlen, &seh, &wsa);
    printf("%s ret=%d wsa=%d seh=0x%lx\n", tag, ret, wsa, (unsigned long)seh);
}

static void read_u32_opt(const char *tag, SOCKET s, int level, int optname)
{
    DWORD val = 0xCCCCCCCCu;
    int len = 4;
    DWORD seh = 0;
    int wsa = 0;
    int ret = safe_getsockopt(s, level, optname, (char *)&val, &len, &seh, &wsa);
    printf("%s ret=%d wsa=%d len=%d val=0x%lx(%lu)\n",
           tag, ret, wsa, len, (unsigned long)val, (unsigned long)val);
}

static void test_bad_handles(void)
{
    probe_get_raw("bad-inv-known", INVALID_SOCKET, SOL_SOCKET, SO_TYPE, 1, 1, 4);
    probe_get_raw("bad-inv-unk-opt", INVALID_SOCKET, SOL_SOCKET, 0x7FFF, 1, 1, 4);
    probe_get_raw("bad-inv-unk-lvl", INVALID_SOCKET, 0x7FFF, 0x7FFF, 1, 1, 4);
    probe_get_raw("bad-inv-nulls", INVALID_SOCKET, 0x7FFF, 0x7FFF, 0, 0, 0);
    probe_get_raw("bad-dead-known", (SOCKET)0xDEAD, SOL_SOCKET, SO_TYPE, 1, 1, 4);
    probe_get_raw("bad-dead-nulls", (SOCKET)0xDEAD, 0x7FFF, 0x7FFF, 0, 0, 0);
    probe_set_raw("bad-set-inv-null", INVALID_SOCKET, 0x7FFF, 0x7FFF, NULL, 0);
    probe_set_raw("bad-set-dead-null", (SOCKET)0xDEAD, 0x7FFF, 0x7FFF, NULL, 0);
}

static void test_timeouts_on(const char *kind, SOCKET s)
{
    static const DWORD vals[] = { 0, 1, 250, 5000, 0xFFFFFFFFu };
    static const int set_lens[] = { -1, 0, 1, 3, 4, 8 };
    static const int get_lens[] = { -1, 0, 1, 3, 4, 8 };
    char label[128];
    int i, which;

    for (which = 0; which < 2; which++) {
        int opt = which == 0 ? SO_SNDTIMEO : SO_RCVTIMEO;
        const char *oname = which == 0 ? "sndtimeo" : "rcvtimeo";
        unsigned char setbuf[8] = { 0xFA, 0x00, 0x00, 0x00, 0xEF, 0xBE, 0xAD, 0xDE };
        DWORD marker;

        sprintf(label, "timeo-%s-%s-init", kind, oname);
        read_u32_opt(label, s, SOL_SOCKET, opt);

        for (i = 0; i < (int)(sizeof(vals) / sizeof(vals[0])); i++) {
            DWORD v = vals[i];
            sprintf(label, "timeo-%s-%s-set-%d", kind, oname, i);
            probe_set_raw(label, s, SOL_SOCKET, opt, (const unsigned char *)&v, 4);
            sprintf(label, "timeo-%s-%s-get-%d", kind, oname, i);
            read_u32_opt(label, s, SOL_SOCKET, opt);
        }

        /* Set to 777, then try NULL and various lengths on setsockopt. */
        marker = 777;
        setsockopt(s, SOL_SOCKET, opt, (const char *)&marker, 4);

        sprintf(label, "timeo-%s-%s-set-null4", kind, oname);
        probe_set_raw(label, s, SOL_SOCKET, opt, NULL, 4);
        sprintf(label, "timeo-%s-%s-after-null4", kind, oname);
        read_u32_opt(label, s, SOL_SOCKET, opt);

        sprintf(label, "timeo-%s-%s-set-null0", kind, oname);
        probe_set_raw(label, s, SOL_SOCKET, opt, NULL, 0);
        sprintf(label, "timeo-%s-%s-after-null0", kind, oname);
        read_u32_opt(label, s, SOL_SOCKET, opt);

        for (i = 0; i < (int)(sizeof(set_lens) / sizeof(set_lens[0])); i++) {
            marker = 777;
            setsockopt(s, SOL_SOCKET, opt, (const char *)&marker, 4);
            sprintf(label, "timeo-%s-%s-set-len%d", kind, oname, set_lens[i]);
            probe_set_raw(label, s, SOL_SOCKET, opt, setbuf, set_lens[i]);
            sprintf(label, "timeo-%s-%s-after-len%d", kind, oname, set_lens[i]);
            read_u32_opt(label, s, SOL_SOCKET, opt);
        }

        /* Set distinct byte pattern and test getsockopt buffer/length cases. */
        marker = which == 0 ? 0x01020304u : 0x05060708u;
        setsockopt(s, SOL_SOCKET, opt, (const char *)&marker, 4);

        sprintf(label, "timeo-%s-%s-get-null-null", kind, oname);
        probe_get_raw(label, s, SOL_SOCKET, opt, 0, 0, 0);
        sprintf(label, "timeo-%s-%s-get-buf-null", kind, oname);
        probe_get_raw(label, s, SOL_SOCKET, opt, 1, 0, 0);
        sprintf(label, "timeo-%s-%s-get-null-len4", kind, oname);
        probe_get_raw(label, s, SOL_SOCKET, opt, 0, 1, 4);
        sprintf(label, "timeo-%s-%s-get-null-len0", kind, oname);
        probe_get_raw(label, s, SOL_SOCKET, opt, 0, 1, 0);

        for (i = 0; i < (int)(sizeof(get_lens) / sizeof(get_lens[0])); i++) {
            sprintf(label, "timeo-%s-%s-get-len%d", kind, oname, get_lens[i]);
            probe_get_raw(label, s, SOL_SOCKET, opt, 1, 1, get_lens[i]);
        }

        marker = 0;
        setsockopt(s, SOL_SOCKET, opt, (const char *)&marker, 4);
    }
}

static void test_duplicate_timeout(void)
{
    SOCKET s = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    WSAPROTOCOL_INFOW info;
    DWORD snd = 444, rcv = 555;
    SOCKET dup;

    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (const char *)&snd, 4);
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char *)&rcv, 4);
    memset(&info, 0, sizeof info);
    if (WSADuplicateSocketW(s, GetCurrentProcessId(), &info) == 0) {
        dup = WSASocketW(FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, &info, 0, WSA_FLAG_OVERLAPPED);
        read_u32_opt("timeo-dup-snd-init", dup, SOL_SOCKET, SO_SNDTIMEO);
        read_u32_opt("timeo-dup-rcv-init", dup, SOL_SOCKET, SO_RCVTIMEO);
        snd = 222;
        rcv = 333;
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, (const char *)&snd, 4);
        setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char *)&rcv, 4);
        read_u32_opt("timeo-dup-orig-snd-after", s, SOL_SOCKET, SO_SNDTIMEO);
        read_u32_opt("timeo-dup-copy-snd-after", dup, SOL_SOCKET, SO_SNDTIMEO);
        read_u32_opt("timeo-dup-copy-rcv-after", dup, SOL_SOCKET, SO_RCVTIMEO);
        closesocket(dup);
    }
    closesocket(s);
}

struct named_int {
    const char *name;
    int val;
};

static void test_unknowns_on(const char *kind, SOCKET s)
{
    static const struct named_int levels[] = {
        { "sol", SOL_SOCKET },
        { "ip", IPPROTO_IP },
        { "icmp", 1 },
        { "tcp", IPPROTO_TCP },
        { "udp", IPPROTO_UDP },
        { "ipv6", 41 },
        { "lvl999", 999 },
        { "lvl7fff", 0x7FFF },
        { "lvlm1", -1 },
    };
    static const struct named_int opts[] = {
        { "0", 0 },
        { "7fff", 0x7FFF },
        { "1999", 0x1999 },
        { "2999", 0x2999 },
        { "3999", 0x3999 },
        { "dead", 0xDEAD },
        { "m1", -1 },
    };
    unsigned char one[4] = { 1, 0, 0, 0 };
    char label[128];
    int li, oi;

    for (li = 0; li < (int)(sizeof(levels) / sizeof(levels[0])); li++) {
        for (oi = 0; oi < (int)(sizeof(opts) / sizeof(opts[0])); oi++) {
            sprintf(label, "unk-get-%s-%s-%s", kind, levels[li].name, opts[oi].name);
            probe_get_raw(label, s, levels[li].val, opts[oi].val, 1, 1, 4);
            sprintf(label, "unk-set-%s-%s-%s", kind, levels[li].name, opts[oi].name);
            probe_set_raw(label, s, levels[li].val, opts[oi].val, one, 4);
        }
    }

    /* Check pointer/length precedence on unknown option & unknown level. */
    sprintf(label, "unk-edge-%s-sol-null-null", kind);
    probe_get_raw(label, s, SOL_SOCKET, 0x7FFF, 0, 0, 0);
    sprintf(label, "unk-edge-%s-sol-null-len4", kind);
    probe_get_raw(label, s, SOL_SOCKET, 0x7FFF, 0, 1, 4);
    sprintf(label, "unk-edge-%s-sol-buf-len0", kind);
    probe_get_raw(label, s, SOL_SOCKET, 0x7FFF, 1, 1, 0);
    sprintf(label, "unk-edge-%s-sol-buf-len1", kind);
    probe_get_raw(label, s, SOL_SOCKET, 0x7FFF, 1, 1, 1);
    sprintf(label, "unk-edge-%s-lvl7fff-null-len4", kind);
    probe_get_raw(label, s, 0x7FFF, 0x7FFF, 0, 1, 4);
    sprintf(label, "unk-edge-%s-lvl7fff-buf-len0", kind);
    probe_get_raw(label, s, 0x7FFF, 0x7FFF, 1, 1, 0);
    sprintf(label, "unk-edge-%s-set-sol-null4", kind);
    probe_set_raw(label, s, SOL_SOCKET, 0x7FFF, NULL, 4);
    sprintf(label, "unk-edge-%s-set-sol-len0", kind);
    probe_set_raw(label, s, SOL_SOCKET, 0x7FFF, one, 0);
    sprintf(label, "unk-edge-%s-set-lvl7fff-null4", kind);
    probe_set_raw(label, s, 0x7FFF, 0x7FFF, NULL, 4);
}

struct opt_entry {
    const char *lname;
    int level;
    const char *oname;
    int opt;
};

static const struct opt_entry sweep_opts[] = {
    /* SOL_SOCKET */
    { "sol", SOL_SOCKET, "SO_DEBUG", 0x0001 },
    { "sol", SOL_SOCKET, "SO_ACCEPTCONN", 0x0002 },
    { "sol", SOL_SOCKET, "SO_REUSEADDR", 0x0004 },
    { "sol", SOL_SOCKET, "SO_KEEPALIVE", 0x0008 },
    { "sol", SOL_SOCKET, "SO_DONTROUTE", 0x0010 },
    { "sol", SOL_SOCKET, "SO_BROADCAST", 0x0020 },
    { "sol", SOL_SOCKET, "SO_USELOOPBACK", 0x0040 },
    { "sol", SOL_SOCKET, "SO_LINGER", 0x0080 },
    { "sol", SOL_SOCKET, "SO_OOBINLINE", 0x0100 },
    { "sol", SOL_SOCKET, "SO_DONTLINGER", (int)(~0x0080) },
    { "sol", SOL_SOCKET, "SO_EXCLUSIVEADDRUSE", (int)(~0x0004) },
    { "sol", SOL_SOCKET, "SO_SNDBUF", 0x1001 },
    { "sol", SOL_SOCKET, "SO_RCVBUF", 0x1002 },
    { "sol", SOL_SOCKET, "SO_SNDLOWAT", 0x1003 },
    { "sol", SOL_SOCKET, "SO_RCVLOWAT", 0x1004 },
    { "sol", SOL_SOCKET, "SO_SNDTIMEO", 0x1005 },
    { "sol", SOL_SOCKET, "SO_RCVTIMEO", 0x1006 },
    { "sol", SOL_SOCKET, "SO_ERROR", 0x1007 },
    { "sol", SOL_SOCKET, "SO_TYPE", 0x1008 },
    { "sol", SOL_SOCKET, "SO_GROUP_ID", 0x2001 },
    { "sol", SOL_SOCKET, "SO_GROUP_PRIORITY", 0x2002 },
    { "sol", SOL_SOCKET, "SO_MAX_MSG_SIZE", 0x2003 },
    { "sol", SOL_SOCKET, "PVD_CONFIG", 0x3001 },
    { "sol", SOL_SOCKET, "SO_CONDITIONAL_ACCEPT", 0x3002 },
    { "sol", SOL_SOCKET, "SO_PAUSE_ACCEPT", 0x3003 },
    { "sol", SOL_SOCKET, "SO_RANDOMIZE_PORT", 0x3005 },
    { "sol", SOL_SOCKET, "SO_PORT_SCALABILITY", 0x3006 },
    { "sol", SOL_SOCKET, "SO_REUSE_UNICASTPORT", 0x3007 },
    { "sol", SOL_SOCKET, "SO_REUSE_MULTICASTPORT", 0x3008 },
    { "sol", SOL_SOCKET, "SO_ORIGINAL_DST", 0x300F },
    { "sol", SOL_SOCKET, "SO_UPDATE_ACCEPT_CONTEXT", 0x700B },
    { "sol", SOL_SOCKET, "SO_CONNECT_TIME", 0x700C },
    { "sol", SOL_SOCKET, "SO_UPDATE_CONNECT_CONTEXT", 0x7010 },

    /* IPPROTO_TCP */
    { "tcp", IPPROTO_TCP, "TCP_NODELAY", 1 },
    { "tcp", IPPROTO_TCP, "TCP_EXPEDITED_1122", 2 },
    { "tcp", IPPROTO_TCP, "TCP_KEEPIDLE", 3 },
    { "tcp", IPPROTO_TCP, "TCP_MAXSEG", 4 },
    { "tcp", IPPROTO_TCP, "TCP_MAXRT", 5 },
    { "tcp", IPPROTO_TCP, "TCP_STDURG", 6 },
    { "tcp", IPPROTO_TCP, "TCP_NOURG", 7 },
    { "tcp", IPPROTO_TCP, "TCP_ATMARK", 8 },
    { "tcp", IPPROTO_TCP, "TCP_NOSYNRETRIES", 9 },
    { "tcp", IPPROTO_TCP, "TCP_TIMESTAMPS", 10 },
    { "tcp", IPPROTO_TCP, "TCP_OFFLOAD_PREFERENCE", 11 },
    { "tcp", IPPROTO_TCP, "TCP_CONGESTION_ALGORITHM", 12 },
    { "tcp", IPPROTO_TCP, "TCP_DELAY_FIN_ACK", 13 },
    { "tcp", IPPROTO_TCP, "TCP_MAXRTMS", 14 },
    { "tcp", IPPROTO_TCP, "TCP_FASTOPEN", 15 },
    { "tcp", IPPROTO_TCP, "TCP_KEEPCNT", 16 },
    { "tcp", IPPROTO_TCP, "TCP_KEEPINTVL", 17 },
    { "tcp", IPPROTO_TCP, "TCP_FAIL_CONNECT_ON_ICMP_ERROR", 18 },
    { "tcp", IPPROTO_TCP, "TCP_ICMP_ERROR_INFO", 19 },
    { "tcp", IPPROTO_TCP, "TCP_BSDURGENT", 0x7000 },

    /* IPPROTO_IP */
    { "ip", IPPROTO_IP, "IP_OPTIONS", 1 },
    { "ip", IPPROTO_IP, "IP_HDRINCL", 2 },
    { "ip", IPPROTO_IP, "IP_TOS", 3 },
    { "ip", IPPROTO_IP, "IP_TTL", 4 },
    { "ip", IPPROTO_IP, "IP_MULTICAST_IF", 9 },
    { "ip", IPPROTO_IP, "IP_MULTICAST_TTL", 10 },
    { "ip", IPPROTO_IP, "IP_MULTICAST_LOOP", 11 },
    { "ip", IPPROTO_IP, "IP_ADD_MEMBERSHIP", 12 },
    { "ip", IPPROTO_IP, "IP_DROP_MEMBERSHIP", 13 },
    { "ip", IPPROTO_IP, "IP_DONTFRAGMENT", 14 },
    { "ip", IPPROTO_IP, "IP_PKTINFO", 19 },
    { "ip", IPPROTO_IP, "IP_HOPLIMIT", 21 },
    { "ip", IPPROTO_IP, "IP_PROTECTION_LEVEL", 23 },
    { "ip", IPPROTO_IP, "IP_UNICAST_IF", 31 },
    { "ip", IPPROTO_IP, "IP_RECVTOS", 40 },
    { "ip", IPPROTO_IP, "IP_ORIGINAL_ARRIVAL_IF", 47 },
    { "ip", IPPROTO_IP, "IP_ECN", 50 },
    { "ip", IPPROTO_IP, "IP_PKTINFO_EX", 51 },
    { "ip", IPPROTO_IP, "IP_MTU_DISCOVER", 71 },
    { "ip", IPPROTO_IP, "IP_MTU", 73 },
    { "ip", IPPROTO_IP, "IP_NRT_INTERFACE", 74 },
    { "ip", IPPROTO_IP, "IP_RECVERR", 75 },
    { "ip", IPPROTO_IP, "IP_USER_MTU", 76 },

    /* IPPROTO_IPV6 */
    { "ipv6", 41, "IPV6_HOPOPTS", 1 },
    { "ipv6", 41, "IPV6_HDRINCL", 2 },
    { "ipv6", 41, "IPV6_UNICAST_HOPS", 4 },
    { "ipv6", 41, "IPV6_MULTICAST_IF", 9 },
    { "ipv6", 41, "IPV6_MULTICAST_HOPS", 10 },
    { "ipv6", 41, "IPV6_MULTICAST_LOOP", 11 },
    { "ipv6", 41, "IPV6_ADD_MEMBERSHIP", 12 },
    { "ipv6", 41, "IPV6_DROP_MEMBERSHIP", 13 },
    { "ipv6", 41, "IPV6_DONTFRAG", 14 },
    { "ipv6", 41, "IPV6_PKTINFO", 19 },
    { "ipv6", 41, "IPV6_HOPLIMIT", 21 },
    { "ipv6", 41, "IPV6_PROTECTION_LEVEL", 23 },
    { "ipv6", 41, "IPV6_V6ONLY", 27 },
    { "ipv6", 41, "IPV6_UNICAST_IF", 31 },
    { "ipv6", 41, "IPV6_TCLASS", 39 },
    { "ipv6", 41, "IPV6_RECVTCLASS", 40 },
    { "ipv6", 41, "IPV6_MTU_DISCOVER", 71 },
    { "ipv6", 41, "IPV6_MTU", 72 },
    { "ipv6", 41, "IPV6_NRT_INTERFACE", 74 },
    { "ipv6", 41, "IPV6_RECVERR", 75 },
    { "ipv6", 41, "IPV6_USER_MTU", 76 },

    /* IPPROTO_UDP */
    { "udp", IPPROTO_UDP, "UDP_NOCHECKSUM", 1 },
    { "udp", IPPROTO_UDP, "UDP_SEND_MSG_SIZE", 2 },
    { "udp", IPPROTO_UDP, "UDP_RECV_MAX_COALESCED_SIZE", 3 },
    { "udp", IPPROTO_UDP, "UDP_CHECKSUM_COVERAGE", 20 },
};

static void test_sweep_on(const char *kind, SOCKET s)
{
    char label[128];
    int i;
    for (i = 0; i < (int)(sizeof(sweep_opts) / sizeof(sweep_opts[0])); i++) {
        const struct opt_entry *e = &sweep_opts[i];
        sprintf(label, "get4-%s-%s-%s", kind, e->lname, e->oname);
        probe_get_raw(label, s, e->level, e->opt, 1, 1, 4);
        sprintf(label, "get1-%s-%s-%s", kind, e->lname, e->oname);
        probe_get_raw(label, s, e->level, e->opt, 1, 1, 1);
    }
}

static void roundtrip_opt(const char *tag, SOCKET s, int level, int opt, DWORD set_val)
{
    char label[128];
    sprintf(label, "rt-%s-set", tag);
    probe_set_raw(label, s, level, opt, (const unsigned char *)&set_val, 4);
    sprintf(label, "rt-%s-get4", tag);
    probe_get_raw(label, s, level, opt, 1, 1, 4);
    sprintf(label, "rt-%s-get1", tag);
    probe_get_raw(label, s, level, opt, 1, 1, 1);
    sprintf(label, "rt-%s-get8", tag);
    probe_get_raw(label, s, level, opt, 1, 1, 8);
}

static void test_roundtrips(void)
{
    SOCKET t4 = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    SOCKET u4 = WSASocketW(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    SOCKET t6 = WSASocketW(AF_INET6, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    SOCKET u6 = WSASocketW(AF_INET6, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);

    /* TCP4 round-trips */
    roundtrip_opt("tcp4-keepalive-5", t4, SOL_SOCKET, 0x0008, 5);
    roundtrip_opt("tcp4-keepalive-0", t4, SOL_SOCKET, 0x0008, 0);
    roundtrip_opt("tcp4-dontroute-5", t4, SOL_SOCKET, 0x0010, 5);
    roundtrip_opt("tcp4-oobinline-5", t4, SOL_SOCKET, 0x0100, 5);
    roundtrip_opt("tcp4-broadcast-1", t4, SOL_SOCKET, 0x0020, 1);
    roundtrip_opt("tcp4-sndbuf-32768", t4, SOL_SOCKET, 0x1001, 32768);
    roundtrip_opt("tcp4-rcvbuf-32768", t4, SOL_SOCKET, 0x1002, 32768);
    roundtrip_opt("tcp4-condaccept-5", t4, SOL_SOCKET, 0x3002, 5);
    roundtrip_opt("tcp4-nodelay-5", t4, IPPROTO_TCP, 1, 5);
    roundtrip_opt("tcp4-nodelay-0", t4, IPPROTO_TCP, 1, 0);
    roundtrip_opt("tcp4-keepidle-30", t4, IPPROTO_TCP, 3, 30);
    roundtrip_opt("tcp4-keepcnt-5", t4, IPPROTO_TCP, 16, 5);
    roundtrip_opt("tcp4-keepintvl-2", t4, IPPROTO_TCP, 17, 2);
    roundtrip_opt("tcp4-ttl-64", t4, IPPROTO_IP, 4, 64);
    roundtrip_opt("tcp4-ttl-300", t4, IPPROTO_IP, 4, 300);
    roundtrip_opt("tcp4-tos-40", t4, IPPROTO_IP, 3, 0x28);
    roundtrip_opt("tcp4-df-5", t4, IPPROTO_IP, 14, 5);
    roundtrip_opt("tcp4-v6only-0", t4, 41, 27, 0);

    /* Short 1-byte setsockopt on TCP_NODELAY and SO_KEEPALIVE */
    {
        unsigned char b1 = 1;
        probe_set_raw("rt-tcp4-nodelay-set1", t4, IPPROTO_TCP, 1, &b1, 1);
        probe_get_raw("rt-tcp4-nodelay-after-set1", t4, IPPROTO_TCP, 1, 1, 1, 4);
        probe_set_raw("rt-tcp4-keepalive-set1", t4, SOL_SOCKET, 0x0008, &b1, 1);
        probe_get_raw("rt-tcp4-keepalive-after-set1", t4, SOL_SOCKET, 0x0008, 1, 1, 4);
    }

    /* UDP4 round-trips */
    roundtrip_opt("udp4-broadcast-5", u4, SOL_SOCKET, 0x0020, 5);
    roundtrip_opt("udp4-broadcast-0", u4, SOL_SOCKET, 0x0020, 0);
    roundtrip_opt("udp4-dontroute-5", u4, SOL_SOCKET, 0x0010, 5);
    roundtrip_opt("udp4-keepalive-1", u4, SOL_SOCKET, 0x0008, 1);
    roundtrip_opt("udp4-linger", u4, SOL_SOCKET, 0x0080, 0x00050001u);
    roundtrip_opt("udp4-dontlinger", u4, SOL_SOCKET, (int)(~0x0080), 0);
    roundtrip_opt("udp4-oobinline-1", u4, SOL_SOCKET, 0x0100, 1);
    roundtrip_opt("udp4-sndbuf-32768", u4, SOL_SOCKET, 0x1001, 32768);
    roundtrip_opt("udp4-rcvbuf-32768", u4, SOL_SOCKET, 0x1002, 32768);
    roundtrip_opt("udp4-nodelay-1", u4, IPPROTO_TCP, 1, 1);
    roundtrip_opt("udp4-ttl-64", u4, IPPROTO_IP, 4, 64);
    roundtrip_opt("udp4-mcast-ttl-4", u4, IPPROTO_IP, 10, 4);
    roundtrip_opt("udp4-mcast-loop-0", u4, IPPROTO_IP, 11, 0);
    roundtrip_opt("udp4-df-5", u4, IPPROTO_IP, 14, 5);
    roundtrip_opt("udp4-nochecksum-5", u4, IPPROTO_UDP, 1, 5);

    /* IPv6 round-trips */
    if (t6 != INVALID_SOCKET) {
        roundtrip_opt("tcp6-v6only-0", t6, 41, 27, 0);
        roundtrip_opt("tcp6-v6only-5", t6, 41, 27, 5);
        roundtrip_opt("tcp6-hops-64", t6, 41, 4, 64);
        roundtrip_opt("tcp6-tclass-40", t6, 41, 39, 0x28);
        closesocket(t6);
    }
    if (u6 != INVALID_SOCKET) {
        roundtrip_opt("udp6-v6only-0", u6, 41, 27, 0);
        roundtrip_opt("udp6-hops-64", u6, 41, 4, 64);
        roundtrip_opt("udp6-tclass-40", u6, 41, 39, 0x28);
        roundtrip_opt("udp6-dontfrag-5", u6, 41, 14, 5);
        closesocket(u6);
    }

    closesocket(t4);
    closesocket(u4);
}

static void test_states_and_protocol_info(void)
{
    SOCKET l = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    SOCKET c = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    SOCKET u = WSASocketW(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    SOCKET a;
    struct sockaddr_in sin;
    int slen = sizeof sin;
    WSAPROTOCOL_INFOA info_a;
    WSAPROTOCOL_INFOW info_w;
    DWORD seh = 0;
    int wsa = 0, len, ret;

    read_u32_opt("state-tcp-fresh-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN);
    read_u32_opt("state-tcp-fresh-maxmsg", l, SOL_SOCKET, SO_MAX_MSG_SIZE);
    read_u32_opt("state-udp-fresh-acceptconn", u, SOL_SOCKET, SO_ACCEPTCONN);
    read_u32_opt("state-udp-fresh-maxmsg", u, SOL_SOCKET, SO_MAX_MSG_SIZE);
    probe_get_raw("state-udp-connect-time", u, SOL_SOCKET, 0x700C, 1, 1, 4);

    memset(&sin, 0, sizeof sin);
    sin.sin_family = AF_INET;
    sin.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(l, (struct sockaddr *)&sin, sizeof sin);
    getsockname(l, (struct sockaddr *)&sin, &slen);
    read_u32_opt("state-tcp-bound-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN);

    listen(l, 5);
    read_u32_opt("state-tcp-listen-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN);

    connect(c, (struct sockaddr *)&sin, sizeof sin);
    a = accept(l, NULL, NULL);
    read_u32_opt("state-tcp-client-acceptconn", c, SOL_SOCKET, SO_ACCEPTCONN);
    read_u32_opt("state-tcp-accepted-acceptconn", a, SOL_SOCKET, SO_ACCEPTCONN);
    read_u32_opt("state-tcp-connected-maxmsg", c, SOL_SOCKET, SO_MAX_MSG_SIZE);

    /* SO_PROTOCOL_INFOA and W on TCP4 and UDP4 */
    probe_get_raw("protoinfo-tcp4-a-short", l, SOL_SOCKET, SO_PROTOCOL_INFOA, 1, 1, 4);
    probe_get_raw("protoinfo-tcp4-w-short", l, SOL_SOCKET, SO_PROTOCOL_INFOW, 1, 1, 4);

    memset(&info_a, 0, sizeof info_a);
    len = sizeof info_a;
    ret = safe_getsockopt(l, SOL_SOCKET, SO_PROTOCOL_INFOA, (char *)&info_a, &len, &seh, &wsa);
    printf("protoinfo-tcp4-a ret=%d wsa=%d len=%d sizeof=%d fam=%d type=%d proto=%d maxsock=%d minsock=%d flags1=0x%lx msg=%lu\n",
           ret, wsa, len, (int)sizeof(info_a), info_a.iAddressFamily, info_a.iSocketType, info_a.iProtocol,
           info_a.iMaxSockAddr, info_a.iMinSockAddr, (unsigned long)info_a.dwServiceFlags1, (unsigned long)info_a.dwMessageSize);

    memset(&info_w, 0, sizeof info_w);
    len = sizeof info_w;
    ret = safe_getsockopt(l, SOL_SOCKET, SO_PROTOCOL_INFOW, (char *)&info_w, &len, &seh, &wsa);
    printf("protoinfo-tcp4-w ret=%d wsa=%d len=%d sizeof=%d fam=%d type=%d proto=%d maxsock=%d minsock=%d flags1=0x%lx msg=%lu\n",
           ret, wsa, len, (int)sizeof(info_w), info_w.iAddressFamily, info_w.iSocketType, info_w.iProtocol,
           info_w.iMaxSockAddr, info_w.iMinSockAddr, (unsigned long)info_w.dwServiceFlags1, (unsigned long)info_w.dwMessageSize);

    memset(&info_w, 0, sizeof info_w);
    len = sizeof info_w;
    ret = safe_getsockopt(u, SOL_SOCKET, SO_PROTOCOL_INFOW, (char *)&info_w, &len, &seh, &wsa);
    printf("protoinfo-udp4-w ret=%d wsa=%d len=%d sizeof=%d fam=%d type=%d proto=%d maxsock=%d minsock=%d flags1=0x%lx msg=%lu\n",
           ret, wsa, len, (int)sizeof(info_w), info_w.iAddressFamily, info_w.iSocketType, info_w.iProtocol,
           info_w.iMaxSockAddr, info_w.iMinSockAddr, (unsigned long)info_w.dwServiceFlags1, (unsigned long)info_w.dwMessageSize);

    /* Read-only options rejected by setsockopt? */
    {
        DWORD zero = 0;
        probe_set_raw("ro-set-type", l, SOL_SOCKET, SO_TYPE, (const unsigned char *)&zero, 4);
        probe_set_raw("ro-set-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN, (const unsigned char *)&zero, 4);
        probe_set_raw("ro-set-error", l, SOL_SOCKET, SO_ERROR, (const unsigned char *)&zero, 4);
        probe_set_raw("ro-set-maxmsg", u, SOL_SOCKET, SO_MAX_MSG_SIZE, (const unsigned char *)&zero, 4);
        probe_set_raw("ro-set-connect-time", c, SOL_SOCKET, 0x700C, (const unsigned char *)&zero, 4);
        probe_set_raw("ro-set-bsp-state", c, SOL_SOCKET, 0x1009, (const unsigned char *)&zero, 4);
    }

    closesocket(a);
    closesocket(c);
    closesocket(l);
    closesocket(u);
}

int main(void)
{
    WSADATA wsa;
    SOCKET t4, u4, t6, u6, ux;

    WSAStartup(MAKEWORD(2, 2), &wsa);

    printf("sdk SOL_SOCKET=0x%x SO_SNDTIMEO=0x%x SO_RCVTIMEO=0x%x WSAENOPROTOOPT=%d WSAEINVAL=%d WSAEFAULT=%d\n",
           SOL_SOCKET, SO_SNDTIMEO, SO_RCVTIMEO, WSAENOPROTOOPT, WSAEINVAL, WSAEFAULT);
#ifdef TCP_KEEPIDLE
    printf("sdk TCP_KEEPIDLE=%d TCP_KEEPCNT=%d TCP_KEEPINTVL=%d\n", TCP_KEEPIDLE, TCP_KEEPCNT, TCP_KEEPINTVL);
#endif

    test_bad_handles();

    t4 = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    u4 = WSASocketW(AF_INET, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    t6 = WSASocketW(AF_INET6, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    u6 = WSASocketW(AF_INET6, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    ux = WSASocketW(AF_UNIX, SOCK_STREAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED);

    test_timeouts_on("tcp4", t4);
    test_timeouts_on("udp4", u4);
    if (ux != INVALID_SOCKET) test_timeouts_on("unix", ux);
    test_duplicate_timeout();

    test_unknowns_on("tcp4", t4);
    test_unknowns_on("udp4", u4);
    if (t6 != INVALID_SOCKET) test_unknowns_on("tcp6", t6);
    if (u6 != INVALID_SOCKET) test_unknowns_on("udp6", u6);
    if (ux != INVALID_SOCKET) test_unknowns_on("unix", ux);

    test_sweep_on("tcp4", t4);
    test_sweep_on("udp4", u4);
    if (t6 != INVALID_SOCKET) test_sweep_on("tcp6", t6);
    if (u6 != INVALID_SOCKET) test_sweep_on("udp6", u6);
    if (ux != INVALID_SOCKET) test_sweep_on("unix", ux);

    closesocket(t4);
    closesocket(u4);
    if (t6 != INVALID_SOCKET) closesocket(t6);
    if (u6 != INVALID_SOCKET) closesocket(u6);
    if (ux != INVALID_SOCKET) closesocket(ux);

    test_roundtrips();
    test_states_and_protocol_info();

    WSACleanup();
    return 0;
}
