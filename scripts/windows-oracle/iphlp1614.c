/* IP Helper's routes and neighbours, the thread compartment ids and
 * NTDLL's IP address text functions (#1614): MIB_IPFORWARD_ROW2's,
 * MIB_IPNET_ROW2's and SOCKADDR_INET's layouts; GetIpForwardTable2,
 * GetBestRoute2, GetIpNetTable2, GetIpNetEntry2 and ResolveIpNetEntry2
 * on the runner (its addresses printed by role, never as they are: A its
 * address, G its gateway, N and B its subnet's network and broadcast
 * addresses, N+k one in its subnet, Xk any other; c the card's interface,
 * l the loopback one, o another); Get/SetCurrentThreadCompartmentId; and
 * RtlIpv4/6AddressToString(Ex)A/W and RtlIpv4/6StringToAddress(Ex)A/W.
 *
 * cl /nologo /W3 /MT iphlp1614.c iphlpapi.lib ws2_32.lib
 */
#include <winsock2.h>
#include <ws2ipdef.h>
#include <iphlpapi.h>
#include <netioapi.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>

typedef ULONG NTSTATUS_;

static ULONG gA, gG, gN, gB, gMask, gPfx; /* host order */
static NET_IFINDEX gCard, gLoop;
static UCHAR gGwMac[32];
static ULONG gGwMacLen;
static UCHAR gOwnMac[32];
static ULONG gOwnMacLen;
static ULONG gOther[64];
static int gOthers;

static const char *v4(ULONG a, char *buf)
{
    int i;
    if (a == 0 || (a >> 24) == 127 || a >= 0xE0000000) {
        sprintf(buf, "%lu.%lu.%lu.%lu", a >> 24, (a >> 16) & 255, (a >> 8) & 255, a & 255);
        return buf;
    }
    if (a == gA) return "A";
    if (a == gG) return "G";
    if (a == gN) return "N";
    if (a == gB) return "B";
    if (gMask && (a & gMask) == gN) {
        sprintf(buf, "N+%lu", a - gN);
        return buf;
    }
    for (i = 0; i < gOthers; i++)
        if (gOther[i] == a) break;
    if (i == gOthers && gOthers < 64) gOther[gOthers++] = a;
    sprintf(buf, "X%d", i);
    return buf;
}

static const char *ifname(NET_IFINDEX i, char *buf)
{
    if (i == 0) return "0";
    if (i == gCard) return "c";
    if (i == gLoop) return "l";
    sprintf(buf, "o");
    return buf;
}

/* A SOCKADDR_INET as text: its family, then the address by role. */
static void sa(const char *tag, const SOCKADDR_INET *s)
{
    char b[32];
    if (s->si_family == AF_INET) {
        printf(" %s=v4:%s:%u", tag, v4(ntohl(s->Ipv4.sin_addr.s_addr), b), ntohs(s->Ipv4.sin_port));
    } else if (s->si_family == AF_INET6) {
        /* By role too: a v4-mapped address's IPv4 part, a link-local
         * address's interface identifier ("iid" when not 0 or 1). */
        const UCHAR *b6 = s->Ipv6.sin6_addr.s6_addr;
        int i, mapped = 1, ll = b6[0] == 0xfe && (b6[1] & 0xc0) == 0x80, iid = 0;
        for (i = 0; i < 10; i++) mapped &= b6[i] == 0;
        mapped &= b6[10] == 0xff && b6[11] == 0xff;
        for (i = 8; i < 15; i++) iid |= b6[i];
        printf(" %s=v6:", tag);
        if (mapped) printf("::ffff:%s", v4(((ULONG)b6[12] << 24) | ((ULONG)b6[13] << 16) | ((ULONG)b6[14] << 8) | b6[15], b));
        else if (ll && (iid || b6[15] > 1)) printf("fe80::iid");
        else for (i = 0; i < 16; i++) printf("%02x", b6[i]);
        printf(":%u:scope%s:flow%lu", ntohs(s->Ipv6.sin6_port), s->Ipv6.sin6_scope_id == gCard ? "c" : "?", s->Ipv6.sin6_flowinfo);
        if (s->Ipv6.sin6_scope_id != gCard) printf(":scopeval%lu", s->Ipv6.sin6_scope_id);
    } else {
        const UCHAR *p = (const UCHAR *)s;
        int i, nz = 0;
        for (i = 0; i < (int)sizeof *s; i++) nz |= p[i];
        printf(" %s=fam%u%s", tag, s->si_family, nz ? "" : "(zero)");
    }
}

static void route(const char *tag, const MIB_IPFORWARD_ROW2 *r)
{
    char b[32];
    printf("%s iftype=%u if=%s", tag, (unsigned)r->InterfaceLuid.Info.IfType, ifname(r->InterfaceIndex, b));
    sa("dest", &r->DestinationPrefix.Prefix);
    printf("/%u", r->DestinationPrefix.PrefixLength);
    sa("next", &r->NextHop);
    printf(" site=%u valid=0x%lx pref=0x%lx metric=%lu proto=%d loop=%u autoconf=%u publish=%u immortal=%u age_nonzero=%d origin=%d\n",
           r->SitePrefixLength, r->ValidLifetime, r->PreferredLifetime, r->Metric, (int)r->Protocol, r->Loopback,
           r->AutoconfigureAddress, r->Publish, r->Immortal, r->Age != 0, (int)r->Origin);
}

static const char *mac(const UCHAR *m, ULONG len, ULONG a)
{
    ULONG i, zero = 1, ff = 1;
    for (i = 0; i < len && i < 32; i++) {
        if (m[i]) zero = 0;
        if (m[i] != 0xFF) ff = 0;
    }
    if (len == 0) return "none";
    if (zero) return "zero";
    if (ff) return "bcast";
    if (len == 6 && m[0] == 1 && m[1] == 0 && m[2] == 0x5e)
        return (m[3] == ((a >> 16) & 0x7f) && m[4] == ((a >> 8) & 255) && m[5] == (a & 255)) ? "mcast-of-addr" : "mcast-other";
    if (len == 6 && m[0] == 0x33 && m[1] == 0x33) return "mcast6";
    if (gGwMacLen && len == gGwMacLen && memcmp(m, gGwMac, len) == 0) return "gwmac";
    if (gOwnMacLen && len == gOwnMacLen && memcmp(m, gOwnMac, len) == 0) return "ownmac";
    return "other";
}

static void neigh(const char *tag, const MIB_IPNET_ROW2 *r)
{
    char b[32];
    ULONG a = r->Address.si_family == AF_INET ? ntohl(r->Address.Ipv4.sin_addr.s_addr) : 0;
    printf("%s iftype=%u if=%s", tag, (unsigned)r->InterfaceLuid.Info.IfType, ifname(r->InterfaceIndex, b));
    sa("addr", &r->Address);
    printf(" maclen=%lu mac=%s state=%d router=%u unreach=%u flags=0x%02x reach=0x%lx\n", r->PhysicalAddressLength,
           mac(r->PhysicalAddress, r->PhysicalAddressLength, a), (int)r->State, r->IsRouter, r->IsUnreachable,
           r->Flags, r->ReachabilityTime.LastReachable);
}

static SOCKADDR_INET in4(ULONG a)
{
    SOCKADDR_INET s;
    memset(&s, 0, sizeof s);
    s.Ipv4.sin_family = AF_INET;
    s.Ipv4.sin_addr.s_addr = htonl(a);
    return s;
}

static SOCKADDR_INET in6(const char *hex32, ULONG scope)
{
    SOCKADDR_INET s;
    int i;
    memset(&s, 0, sizeof s);
    s.Ipv6.sin6_family = AF_INET6;
    for (i = 0; i < 16; i++) {
        unsigned v;
        sscanf(hex32 + 2 * i, "%2x", &v);
        s.Ipv6.sin6_addr.s6_addr[i] = (UCHAR)v;
    }
    s.Ipv6.sin6_scope_id = scope;
    return s;
}

static void layouts(void)
{
    printf("sizeof sockaddr_inet=%u in=%u in6=%u prefix=%u fwd=%u fwdtable=%u net=%u nettable=%u\n",
           (unsigned)sizeof(SOCKADDR_INET), (unsigned)sizeof(SOCKADDR_IN), (unsigned)sizeof(SOCKADDR_IN6),
           (unsigned)sizeof(IP_ADDRESS_PREFIX), (unsigned)sizeof(MIB_IPFORWARD_ROW2),
           (unsigned)sizeof(MIB_IPFORWARD_TABLE2), (unsigned)sizeof(MIB_IPNET_ROW2), (unsigned)sizeof(MIB_IPNET_TABLE2));
#define F(f) printf("fwd off %s=%u\n", #f, (unsigned)offsetof(MIB_IPFORWARD_ROW2, f))
    F(InterfaceLuid); F(InterfaceIndex); F(DestinationPrefix); F(DestinationPrefix.PrefixLength); F(NextHop);
    F(SitePrefixLength); F(ValidLifetime); F(PreferredLifetime); F(Metric); F(Protocol); F(Loopback);
    F(AutoconfigureAddress); F(Publish); F(Immortal); F(Age); F(Origin);
#undef F
#define F(f) printf("net off %s=%u\n", #f, (unsigned)offsetof(MIB_IPNET_ROW2, f))
    F(Address); F(InterfaceIndex); F(InterfaceLuid); F(PhysicalAddress); F(PhysicalAddressLength); F(State);
    F(Flags); F(ReachabilityTime);
#undef F
    printf("table off fwd_rows=%u net_rows=%u\n", (unsigned)offsetof(MIB_IPFORWARD_TABLE2, Table),
           (unsigned)offsetof(MIB_IPNET_TABLE2, Table));
}

/* The runner's card, address, gateway and subnet, from its route to a
 * public address. */
static void learn(void)
{
    MIB_IPFORWARD_ROW2 r;
    SOCKADDR_INET d = in4(0x08080808), s;
    PMIB_UNICASTIPADDRESS_TABLE u = NULL;
    ULONG i;
    DWORD e = GetBestRoute2(NULL, 0, NULL, &d, 0, &r, &s);
    printf("learn ret=%lu\n", e);
    if (e) return;
    gCard = r.InterfaceIndex;
    gA = ntohl(s.Ipv4.sin_addr.s_addr);
    gG = ntohl(r.NextHop.Ipv4.sin_addr.s_addr);
    d = in4(0x7f000001);
    if (GetBestInterfaceEx((struct sockaddr *)&d, &gLoop)) gLoop = 1;
    if (GetUnicastIpAddressTable(AF_INET, &u) == 0) {
        for (i = 0; i < u->NumEntries; i++)
            if (u->Table[i].InterfaceIndex == gCard) gPfx = u->Table[i].OnLinkPrefixLength;
        FreeMibTable(u);
    }
    {
        MIB_IF_ROW2 row;
        memset(&row, 0, sizeof row);
        row.InterfaceIndex = gCard;
        if (GetIfEntry2(&row) == 0) {
            gOwnMacLen = row.PhysicalAddressLength;
            memcpy(gOwnMac, row.PhysicalAddress, 32);
        }
    }
    gMask = gPfx ? 0xFFFFFFFFul << (32 - gPfx) : 0;
    gN = gA & gMask;
    gB = gN | ~gMask;
    printf("learn prefix=%lu gw_in_subnet=%d loop_index_is_1=%d\n", gPfx, (gG & gMask) == gN, gLoop == 1);
}

static void forward_table(const char *tag, ADDRESS_FAMILY f)
{
    PMIB_IPFORWARD_TABLE2 t = (PMIB_IPFORWARD_TABLE2)(ULONG_PTR)0x1234;
    DWORD e = GetIpForwardTable2(f, &t);
    ULONG i, v4n = 0, v6n = 0;
    printf("fwdtable %s ret=%lu ptr_changed=%d\n", tag, e, t != (PMIB_IPFORWARD_TABLE2)(ULONG_PTR)0x1234);
    if (e) return;
    for (i = 0; i < t->NumEntries; i++) {
        if (t->Table[i].DestinationPrefix.Prefix.si_family == AF_INET) v4n++;
        else v6n++;
    }
    printf("fwdtable %s count=%lu v4=%lu v6=%lu\n", tag, t->NumEntries, v4n, v6n);
    for (i = 0; i < t->NumEntries; i++) {
        char name[64];
        if (t->Table[i].DestinationPrefix.Prefix.si_family != AF_INET) continue;
        sprintf(name, "fwd %s[%lu]", tag, i);
        route(name, &t->Table[i]);
    }
    FreeMibTable(t);
}

static void best(const char *tag, const NET_LUID *luid, NET_IFINDEX index, const SOCKADDR_INET *src,
                 const SOCKADDR_INET *dst, ULONG options, int no_row, int no_source)
{
    MIB_IPFORWARD_ROW2 r;
    SOCKADDR_INET s;
    DWORD e = 0;
    int ok = 1;
    DWORD code = 0;
    memset(&r, 0xCC, sizeof r);
    memset(&s, 0xCC, sizeof s);
    __try {
        e = GetBestRoute2((PNET_LUID)luid, index, src, dst, options, no_row ? NULL : &r, no_source ? NULL : &s);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        ok = 0;
    }
    if (!ok) {
        printf("best %s fault=0x%08lx\n", tag, code);
        return;
    }
    printf("best %s ret=%lu row_touched=%d source_touched=%d\n", tag, e, ((UCHAR *)&r)[0] != 0xCC || ((UCHAR *)&r)[8] != 0xCC,
           ((UCHAR *)&s)[0] != 0xCC);
    if (e == 0 || ((UCHAR *)&r)[8] != 0xCC) {
        char name[64];
        sprintf(name, "best %s row", tag);
        route(name, &r);
        printf("best %s", tag);
        sa("source", &s);
        printf("\n");
    }
}

static void routes(void)
{
    SOCKADDR_INET d, s, z;
    MIB_IPFORWARD_ROW2 r;
    NET_LUID luid;
    memset(&z, 0, sizeof z);
    forward_table("v4", AF_INET);
    forward_table("unspec", AF_UNSPEC);
    forward_table("v6", AF_INET6);
    forward_table("f99", 99);
    printf("fwdtable null ret=%lu\n", GetIpForwardTable2(AF_INET, NULL));

    d = in4(0x08080808); best("public", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(0x7f000001); best("loopback", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(0x7f010203); best("loopback2", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(gA); best("own", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(gG); best("gateway", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(gB - 1 == gA ? gB - 2 : gB - 1); best("subnet", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(gB); best("subnetbcast", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(0xFFFFFFFF); best("bcast", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(0xE0000001); best("mcast", NULL, 0, NULL, &d, 0, 0, 0);
    d = in4(0); best("any", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("00000000000000000000000000000001", 0); best("v6loop", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("20010db8000000000000000000000001", 0); best("v6doc", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("2a000000000000000000000000000001", 0); best("v6public", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("fe800000000000000000000000000001", 0); best("v6ll", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("00000000000000000000ffff08080808", 0); best("v4mapped", NULL, 0, NULL, &d, 0, 0, 0);
    best("zerodest", NULL, 0, NULL, &z, 0, 0, 0);
    d = in4(0x08080808); d.si_family = 99; best("f99", NULL, 0, NULL, &d, 0, 0, 0);
    best("nulldest", NULL, 0, NULL, NULL, 0, 0, 0);
    d = in4(0x08080808); best("nullrow", NULL, 0, NULL, &d, 0, 1, 0);
    best("nullsource", NULL, 0, NULL, &d, 0, 0, 1);
    best("loopindex", NULL, gLoop, NULL, &d, 0, 0, 0);
    best("cardindex", NULL, gCard, NULL, &d, 0, 0, 0);
    best("badindex", NULL, 0x7fff1234, NULL, &d, 0, 0, 0);
    if (ConvertInterfaceIndexToLuid(gCard, &luid) == 0) best("cardluid", &luid, 0, NULL, &d, 0, 0, 0);
    if (ConvertInterfaceIndexToLuid(gLoop, &luid) == 0) best("loopluid", &luid, 0, NULL, &d, 0, 0, 0);
    luid.Value = 0x0006000000ffffffull;
    best("badluid", &luid, 0, NULL, &d, 0, 0, 0);
    s = in4(gA); best("src_own", NULL, 0, &s, &d, 0, 0, 0);
    s = in4(0x0afffe01); best("src_foreign", NULL, 0, &s, &d, 0, 0, 0);
    s = in4(0x7f000001); best("src_loop", NULL, 0, &s, &d, 0, 0, 0);
    best("src_zero", NULL, 0, &z, &d, 0, 0, 0);
    best("options1", NULL, 0, NULL, &d, 1, 0, 0);
    best("options_ff", NULL, 0, NULL, &d, 0xFFFFFFFF, 0, 0);
    d = in4(0x7f000001); best("loopback_cardindex", NULL, gCard, NULL, &d, 0, 0, 0);
    d = in4(gA); best("own_loopindex", NULL, gLoop, NULL, &d, 0, 0, 0);
    d = in4(0x08080808); d.Ipv4.sin_port = htons(80); best("public_port", NULL, 0, NULL, &d, 0, 0, 0);
    memset(&r, 0, sizeof r);
    (void)r;
}

static void net_table(const char *tag, ADDRESS_FAMILY f)
{
    PMIB_IPNET_TABLE2 t = (PMIB_IPNET_TABLE2)(ULONG_PTR)0x1234;
    DWORD e = GetIpNetTable2(f, &t);
    ULONG i, v4n = 0, v6n = 0;
    printf("nettable %s ret=%lu ptr_changed=%d\n", tag, e, t != (PMIB_IPNET_TABLE2)(ULONG_PTR)0x1234);
    if (e) return;
    for (i = 0; i < t->NumEntries; i++) {
        if (t->Table[i].Address.si_family == AF_INET) v4n++;
        else v6n++;
    }
    printf("nettable %s count=%lu v4=%lu v6=%lu\n", tag, t->NumEntries, v4n, v6n);
    for (i = 0; i < t->NumEntries; i++) {
        char name[64];
        if (t->Table[i].Address.si_family != AF_INET) continue;
        sprintf(name, "net %s[%lu]", tag, i);
        neigh(name, &t->Table[i]);
    }
    FreeMibTable(t);
}

typedef DWORD (WINAPI *resolve_t)(PMIB_IPNET_ROW2, const SOCKADDR_INET *);

static void entry(const char *tag, int resolve, const SOCKADDR_INET *addr, NET_IFINDEX index, int by_luid,
                  const SOCKADDR_INET *src)
{
    MIB_IPNET_ROW2 r;
    DWORD e = 0;
    DWORD t0 = GetTickCount();
    int ok = 1;
    DWORD code = 0;
    memset(&r, 0, sizeof r);
    if (addr) r.Address = *addr;
    if (by_luid) ConvertInterfaceIndexToLuid(index, &r.InterfaceLuid);
    else r.InterfaceIndex = index;
    __try {
        e = resolve ? ResolveIpNetEntry2(&r, src) : GetIpNetEntry2(&r);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        ok = 0;
    }
    if (!ok) {
        printf("%s %s fault=0x%08lx\n", resolve ? "resolve" : "getnet", tag, code);
        return;
    }
    printf("%s %s ret=%lu slow=%d\n", resolve ? "resolve" : "getnet", tag, e, GetTickCount() - t0 > 500);
    {
        char name[64];
        sprintf(name, "%s %s row", resolve ? "resolve" : "getnet", tag);
        neigh(name, &r);
    }
}

static void neighbours(void)
{
    SOCKADDR_INET a, z, s;
    PMIB_IPNET_TABLE2 t;
    ULONG i;
    memset(&z, 0, sizeof z);
    /* The gateway's MAC, to tell it apart. */
    if (GetIpNetTable2(AF_INET, &t) == 0) {
        for (i = 0; i < t->NumEntries; i++)
            if (t->Table[i].Address.si_family == AF_INET && ntohl(t->Table[i].Address.Ipv4.sin_addr.s_addr) == gG) {
                gGwMacLen = t->Table[i].PhysicalAddressLength;
                memcpy(gGwMac, t->Table[i].PhysicalAddress, 32);
            }
        FreeMibTable(t);
    }
    net_table("v4", AF_INET);
    net_table("unspec", AF_UNSPEC);
    net_table("v6", AF_INET6);
    net_table("f99", 99);
    printf("nettable null ret=%lu\n", GetIpNetTable2(AF_INET, NULL));

    a = in4(gG); entry("gateway", 0, &a, gCard, 0, NULL);
    entry("gateway_luid", 0, &a, gCard, 1, NULL);
    entry("gateway_neither", 0, &a, 0, 0, NULL);
    entry("gateway_loopindex", 0, &a, gLoop, 0, NULL);
    entry("gateway_badindex", 0, &a, 0x7fff1234, 0, NULL);
    a = in4(0xE0000016); entry("mcast22", 0, &a, gCard, 0, NULL);
    a = in4(0xE0000001); entry("mcast1", 0, &a, gCard, 0, NULL);
    a = in4(0xEFFFFFFA); entry("mcastssdp", 0, &a, gCard, 0, NULL);
    a = in4(0xFFFFFFFF); entry("bcast", 0, &a, gCard, 0, NULL);
    a = in4(gB); entry("subnetbcast", 0, &a, gCard, 0, NULL);
    a = in4(gA); entry("own", 0, &a, gCard, 0, NULL);
    a = in4(0x7f000001); entry("loopback", 0, &a, gLoop, 0, NULL);
    a = in4(gB - 2 == gA ? gB - 3 : gB - 2); entry("subnet", 0, &a, gCard, 0, NULL);
    a = in4(0x08080808); entry("public", 0, &a, gCard, 0, NULL);
    a = in6("00000000000000000000000000000001", 0); entry("v6loop", 0, &a, gLoop, 0, NULL);
    entry("zero", 0, &z, gCard, 0, NULL);
    a = in4(gG); a.si_family = 99; entry("f99", 0, &a, gCard, 0, NULL);
    {
        DWORD e = 0;
        __try { e = GetIpNetEntry2(NULL); } __except (EXCEPTION_EXECUTE_HANDLER) { e = 0xdead; }
        printf("getnet null ret=%lu\n", e);
        __try { e = ResolveIpNetEntry2(NULL, NULL); } __except (EXCEPTION_EXECUTE_HANDLER) { e = 0xdead; }
        printf("resolve null ret=%lu\n", e);
    }

    a = in4(gG); entry("gateway", 1, &a, gCard, 0, NULL);
    entry("gateway_neither", 1, &a, 0, 0, NULL);
    entry("gateway_luid", 1, &a, gCard, 1, NULL);
    entry("gateway_loopindex", 1, &a, gLoop, 0, NULL);
    entry("gateway_badindex", 1, &a, 0x7fff1234, 0, NULL);
    s = in4(gA); entry("gateway_src_own", 1, &a, gCard, 0, &s);
    s = in4(0x0afffe01); entry("gateway_src_foreign", 1, &a, gCard, 0, &s);
    entry("gateway_src_zero", 1, &a, gCard, 0, &z);
    a = in4(0x08080808); entry("public", 1, &a, gCard, 0, NULL);
    entry("public_neither", 1, &a, 0, 0, NULL);
    a = in4(0x7f000001); entry("loopback", 1, &a, gLoop, 0, NULL);
    entry("loopback_card", 1, &a, gCard, 0, NULL);
    a = in4(gA); entry("own", 1, &a, gCard, 0, NULL);
    a = in4(0xE0000016); entry("mcast22", 1, &a, gCard, 0, NULL);
    a = in4(0xFFFFFFFF); entry("bcast", 1, &a, gCard, 0, NULL);
    a = in4(gB); entry("subnetbcast", 1, &a, gCard, 0, NULL);
    a = in4(gB - 2 == gA ? gB - 3 : gB - 2); entry("subnet", 1, &a, gCard, 0, NULL);
    entry("subnet_again_get", 0, &a, gCard, 0, NULL);
    a = in6("00000000000000000000000000000001", 0); entry("v6loop", 1, &a, gLoop, 0, NULL);
    entry("zero", 1, &z, gCard, 0, NULL);
    net_table("after", AF_INET);
}

typedef ULONG (WINAPI *get_cid_t)(void);
typedef ULONG (WINAPI *set_cid_t)(ULONG);

static DWORD WINAPI other_thread(LPVOID p)
{
    get_cid_t get = (get_cid_t)p;
    printf("cid other_thread=%lu\n", get());
    return 0;
}

static void compartments(void)
{
    HMODULE h = GetModuleHandleA("iphlpapi.dll");
    const char *names[] = {"GetCurrentThreadCompartmentId", "SetCurrentThreadCompartmentId", "GetCurrentProcessCompartmentId",
                           "SetCurrentProcessCompartmentId", "GetSessionCompartmentId", "GetDefaultCompartmentId",
                           "GetCurrentThreadCompartmentScope", "SetCurrentThreadCompartmentScope", "GetJobCompartmentId"};
    get_cid_t get = (get_cid_t)GetProcAddress(h, "GetCurrentThreadCompartmentId");
    set_cid_t set = (set_cid_t)GetProcAddress(h, "SetCurrentThreadCompartmentId");
    get_cid_t getp = (get_cid_t)GetProcAddress(h, "GetCurrentProcessCompartmentId");
    get_cid_t getd = (get_cid_t)GetProcAddress(h, "GetDefaultCompartmentId");
    ULONG values[] = {1, 0, 2, 0xFFFF, 0xFFFFFFFF, 1};
    int i;
    for (i = 0; i < (int)(sizeof names / sizeof names[0]); i++)
        printf("cid export %s=%d\n", names[i], GetProcAddress(h, names[i]) != NULL);
    if (!get || !set) return;
    {
        ULONG v, e;
        SetLastError(1234);
        v = get();
        e = GetLastError();
        printf("cid get=%lu lasterr=%lu\n", v, e);
    }
    if (getp) printf("cid process=%lu\n", getp());
    if (getd) printf("cid default=%lu\n", getd());
    for (i = 0; i < (int)(sizeof values / sizeof values[0]); i++) {
        ULONG r, e, v;
        SetLastError(1234);
        r = set(values[i]);
        e = GetLastError();
        v = get();
        printf("cid set(%lu) ret=0x%08lx lasterr=%lu get=%lu\n", values[i], r, e, v);
    }
    {
        HANDLE t = CreateThread(NULL, 0, other_thread, (LPVOID)get, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
    }
}

/* NTDLL's text forms. */
typedef PSTR (NTAPI *v4tosa_t)(const struct in_addr *, PSTR);
typedef PWSTR (NTAPI *v4tosw_t)(const struct in_addr *, PWSTR);
typedef NTSTATUS_ (NTAPI *v4tosexa_t)(const struct in_addr *, USHORT, PSTR, PULONG);
typedef NTSTATUS_ (NTAPI *v4tosexw_t)(const struct in_addr *, USHORT, PWSTR, PULONG);
typedef PSTR (NTAPI *v6tosa_t)(const struct in6_addr *, PSTR);
typedef PWSTR (NTAPI *v6tosw_t)(const struct in6_addr *, PWSTR);
typedef NTSTATUS_ (NTAPI *v6tosexa_t)(const struct in6_addr *, ULONG, USHORT, PSTR, PULONG);
typedef NTSTATUS_ (NTAPI *v6tosexw_t)(const struct in6_addr *, ULONG, USHORT, PWSTR, PULONG);
typedef NTSTATUS_ (NTAPI *v4froma_t)(PCSTR, BOOLEAN, PCSTR *, struct in_addr *);
typedef NTSTATUS_ (NTAPI *v4fromw_t)(PCWSTR, BOOLEAN, PCWSTR *, struct in_addr *);
typedef NTSTATUS_ (NTAPI *v4fromexa_t)(PCSTR, BOOLEAN, struct in_addr *, PUSHORT);
typedef NTSTATUS_ (NTAPI *v4fromexw_t)(PCWSTR, BOOLEAN, struct in_addr *, PUSHORT);
typedef NTSTATUS_ (NTAPI *v6froma_t)(PCSTR, PCSTR *, struct in6_addr *);
typedef NTSTATUS_ (NTAPI *v6fromw_t)(PCWSTR, PCWSTR *, struct in6_addr *);
typedef NTSTATUS_ (NTAPI *v6fromexa_t)(PCSTR, struct in6_addr *, PULONG, PUSHORT);
typedef NTSTATUS_ (NTAPI *v6fromexw_t)(PCWSTR, struct in6_addr *, PULONG, PUSHORT);

static HMODULE nt;
#define NTF(type, name) ((type)GetProcAddress(nt, name))

/* A buffer's text, up to its first zero, then where that is; its unused
 * bytes 'Z'. */
static void show_a(const char *buf, int room)
{
    int i;
    printf(" text=\"");
    for (i = 0; i < room && buf[i]; i++) putchar(buf[i]);
    printf("\" nul_at=%d", i < room ? i : -1);
    if (i + 1 < room) printf(" after=%02x", (UCHAR)buf[i + 1]);
}

static void show_w(const WCHAR *buf, int room)
{
    int i;
    printf(" text=\"");
    for (i = 0; i < room && buf[i]; i++) putchar(buf[i] < 128 ? (char)buf[i] : '?');
    printf("\" nul_at=%d", i < room ? i : -1);
    if (i + 1 < room) printf(" after=%04x", buf[i + 1]);
}

static void v4_to_string(const char *tag, ULONG a)
{
    struct in_addr in;
    char b[64];
    WCHAR w[64];
    ULONG len;
    NTSTATUS_ st;
    PSTR end;
    PWSTR wend;
    USHORT ports[] = {0, 80, 65535, 0x1234};
    int i, sizes[] = {-1, 0, 1, 7, 64};
    in.s_addr = htonl(a);
    memset(b, 'Z', sizeof b);
    end = NTF(v4tosa_t, "RtlIpv4AddressToStringA")(&in, b);
    printf("v4tos %s A ret_off=%d", tag, (int)(end - b));
    show_a(b, 64);
    printf("\n");
    for (i = 0; i < 64; i++) w[i] = 'Z';
    wend = NTF(v4tosw_t, "RtlIpv4AddressToStringW")(&in, w);
    printf("v4tos %s W ret_off=%d", tag, (int)(wend - w));
    show_w(w, 64);
    printf("\n");
    for (i = 0; i < 4; i++) {
        memset(b, 'Z', sizeof b);
        len = 64;
        st = NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(&in, htons(ports[i]), b, &len);
        printf("v4tosex %s A port=%u ret=0x%08lx len=%lu", tag, ports[i], st, len);
        show_a(b, 64);
        printf("\n");
        for (len = 0; len < 64; len++) w[len] = 'Z';
        len = 64;
        st = NTF(v4tosexw_t, "RtlIpv4AddressToStringExW")(&in, htons(ports[i]), w, &len);
        printf("v4tosex %s W port=%u ret=0x%08lx len=%lu", tag, ports[i], st, len);
        show_w(w, 64);
        printf("\n");
    }
    /* Buffer sizes: exact (the length asked first), one short, 0, 1. */
    len = 64;
    NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(&in, htons(80), b, &len);
    sizes[0] = (int)len;
    sizes[2] = (int)len - 1;
    for (i = 0; i < 5; i++) {
        memset(b, 'Z', sizeof b);
        len = (ULONG)sizes[i];
        st = NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(&in, htons(80), b, &len);
        printf("v4tosex %s size A room=%d ret=0x%08lx len=%lu first=%02x\n", tag, sizes[i], st, len, (UCHAR)b[0]);
        for (len = 0; len < 64; len++) w[len] = 'Z';
        len = (ULONG)sizes[i];
        st = NTF(v4tosexw_t, "RtlIpv4AddressToStringExW")(&in, htons(80), w, &len);
        printf("v4tosex %s size W room=%d ret=0x%08lx len=%lu first=%04x\n", tag, sizes[i], st, len, w[0]);
    }
}

static void v4_to_string_nulls(void)
{
    struct in_addr in;
    char b[64];
    ULONG len = 64;
    NTSTATUS_ st = 0;
    in.s_addr = htonl(0x01020304);
    __try { st = NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(NULL, 0, b, &len); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v4tosex null_addr ret=0x%08lx len=%lu\n", st, len);
    len = 64;
    __try { st = NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(&in, 0, NULL, &len); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v4tosex null_buf ret=0x%08lx len=%lu\n", st, len);
    __try { st = NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(&in, 0, b, NULL); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v4tosex null_len ret=0x%08lx\n", st);
    len = 0;
    __try { st = NTF(v4tosexa_t, "RtlIpv4AddressToStringExA")(&in, 0, NULL, &len); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v4tosex null_buf_len0 ret=0x%08lx len=%lu\n", st, len);
}

static void v6_to_string(const char *hex32)
{
    struct in6_addr in;
    char b[80];
    WCHAR w[80];
    ULONG len, scopes[] = {0, 5, 0, 5, 0xFFFFFFFF};
    USHORT ports[] = {0, 0, 80, 443, 65535};
    NTSTATUS_ st;
    PSTR end;
    PWSTR wend;
    int i, sizes[4];
    for (i = 0; i < 16; i++) {
        unsigned v;
        sscanf(hex32 + 2 * i, "%2x", &v);
        in.s6_addr[i] = (UCHAR)v;
    }
    memset(b, 'Z', sizeof b);
    end = NTF(v6tosa_t, "RtlIpv6AddressToStringA")(&in, b);
    printf("v6tos %s A ret_off=%d", hex32, (int)(end - b));
    show_a(b, 80);
    printf("\n");
    for (i = 0; i < 80; i++) w[i] = 'Z';
    wend = NTF(v6tosw_t, "RtlIpv6AddressToStringW")(&in, w);
    printf("v6tos %s W ret_off=%d", hex32, (int)(wend - w));
    show_w(w, 80);
    printf("\n");
    for (i = 0; i < 5; i++) {
        memset(b, 'Z', sizeof b);
        len = 80;
        st = NTF(v6tosexa_t, "RtlIpv6AddressToStringExA")(&in, scopes[i], htons(ports[i]), b, &len);
        printf("v6tosex %s A scope=%lu port=%u ret=0x%08lx len=%lu", hex32, scopes[i], ports[i], st, len);
        show_a(b, 80);
        printf("\n");
        for (len = 0; len < 80; len++) w[len] = 'Z';
        len = 80;
        st = NTF(v6tosexw_t, "RtlIpv6AddressToStringExW")(&in, scopes[i], htons(ports[i]), w, &len);
        printf("v6tosex %s W scope=%lu port=%u ret=0x%08lx len=%lu", hex32, scopes[i], ports[i], st, len);
        show_w(w, 80);
        printf("\n");
    }
    len = 80;
    NTF(v6tosexa_t, "RtlIpv6AddressToStringExA")(&in, 5, htons(443), b, &len);
    sizes[0] = (int)len;
    sizes[1] = (int)len - 1;
    sizes[2] = 0;
    sizes[3] = 1;
    for (i = 0; i < 4; i++) {
        memset(b, 'Z', sizeof b);
        len = (ULONG)sizes[i];
        st = NTF(v6tosexa_t, "RtlIpv6AddressToStringExA")(&in, 5, htons(443), b, &len);
        printf("v6tosex %s size A room=%d ret=0x%08lx len=%lu first=%02x\n", hex32, sizes[i], st, len, (UCHAR)b[0]);
        for (len = 0; len < 80; len++) w[len] = 'Z';
        len = (ULONG)sizes[i];
        st = NTF(v6tosexw_t, "RtlIpv6AddressToStringExW")(&in, 5, htons(443), w, &len);
        printf("v6tosex %s size W room=%d ret=0x%08lx len=%lu first=%04x\n", hex32, sizes[i], st, len, w[0]);
    }
}

static void v6_to_string_nulls(void)
{
    struct in6_addr in;
    char b[80];
    ULONG len = 80;
    NTSTATUS_ st = 0;
    memset(&in, 0, sizeof in);
    __try { st = NTF(v6tosexa_t, "RtlIpv6AddressToStringExA")(NULL, 0, 0, b, &len); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v6tosex null_addr ret=0x%08lx len=%lu\n", st, len);
    len = 80;
    __try { st = NTF(v6tosexa_t, "RtlIpv6AddressToStringExA")(&in, 0, 0, NULL, &len); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v6tosex null_buf ret=0x%08lx len=%lu\n", st, len);
    __try { st = NTF(v6tosexa_t, "RtlIpv6AddressToStringExA")(&in, 0, 0, b, NULL); } __except (EXCEPTION_EXECUTE_HANDLER) { st = 0xdead; }
    printf("v6tosex null_len ret=0x%08lx\n", st);
}

static void widen(const char *s, WCHAR *w)
{
    while ((*w++ = (UCHAR)*s++) != 0) {
    }
}

static void v4_from(const char *s)
{
    struct in_addr in;
    PCSTR term;
    PCWSTR wterm;
    WCHAR w[80];
    USHORT port;
    NTSTATUS_ st;
    int strict;
    widen(s, w);
    for (strict = 0; strict < 2; strict++) {
        in.s_addr = 0xCCCCCCCC;
        term = NULL;
        st = NTF(v4froma_t, "RtlIpv4StringToAddressA")(s, (BOOLEAN)strict, &term, &in);
        printf("v4from \"%s\" strict=%d A ret=0x%08lx term=%d addr=%08lx\n", s, strict, st, term ? (int)(term - s) : -1,
               ntohl(in.s_addr));
        in.s_addr = 0xCCCCCCCC;
        wterm = NULL;
        st = NTF(v4fromw_t, "RtlIpv4StringToAddressW")(w, (BOOLEAN)strict, &wterm, &in);
        printf("v4from \"%s\" strict=%d W ret=0x%08lx term=%d addr=%08lx\n", s, strict, st, wterm ? (int)(wterm - w) : -1,
               ntohl(in.s_addr));
        in.s_addr = 0xCCCCCCCC;
        port = 0xCCCC;
        st = NTF(v4fromexa_t, "RtlIpv4StringToAddressExA")(s, (BOOLEAN)strict, &in, &port);
        printf("v4fromex \"%s\" strict=%d A ret=0x%08lx addr=%08lx port=%04x\n", s, strict, st, ntohl(in.s_addr), port);
        in.s_addr = 0xCCCCCCCC;
        port = 0xCCCC;
        st = NTF(v4fromexw_t, "RtlIpv4StringToAddressExW")(w, (BOOLEAN)strict, &in, &port);
        printf("v4fromex \"%s\" strict=%d W ret=0x%08lx addr=%08lx port=%04x\n", s, strict, st, ntohl(in.s_addr), port);
    }
}

static void hex6(const struct in6_addr *in)
{
    int i;
    for (i = 0; i < 16; i++) printf("%02x", in->s6_addr[i]);
}

static void v6_from(const char *s)
{
    struct in6_addr in;
    PCSTR term;
    PCWSTR wterm;
    WCHAR w[80];
    USHORT port;
    ULONG scope;
    NTSTATUS_ st;
    widen(s, w);
    memset(&in, 0xCC, sizeof in);
    term = NULL;
    st = NTF(v6froma_t, "RtlIpv6StringToAddressA")(s, &term, &in);
    printf("v6from \"%s\" A ret=0x%08lx term=%d addr=", s, st, term ? (int)(term - s) : -1);
    hex6(&in);
    printf("\n");
    memset(&in, 0xCC, sizeof in);
    wterm = NULL;
    st = NTF(v6fromw_t, "RtlIpv6StringToAddressW")(w, &wterm, &in);
    printf("v6from \"%s\" W ret=0x%08lx term=%d addr=", s, st, wterm ? (int)(wterm - w) : -1);
    hex6(&in);
    printf("\n");
    memset(&in, 0xCC, sizeof in);
    scope = 0xCCCCCCCC;
    port = 0xCCCC;
    st = NTF(v6fromexa_t, "RtlIpv6StringToAddressExA")(s, &in, &scope, &port);
    printf("v6fromex \"%s\" A ret=0x%08lx scope=%lx port=%04x addr=", s, st, scope, port);
    hex6(&in);
    printf("\n");
    memset(&in, 0xCC, sizeof in);
    scope = 0xCCCCCCCC;
    port = 0xCCCC;
    st = NTF(v6fromexw_t, "RtlIpv6StringToAddressExW")(w, &in, &scope, &port);
    printf("v6fromex \"%s\" W ret=0x%08lx scope=%lx port=%04x addr=", s, st, scope, port);
    hex6(&in);
    printf("\n");
}

static void text_forms(void)
{
    static const char *v6[] = {
        "00000000000000000000000000000000", "00000000000000000000000000000001", "00010000000000000000000000000000",
        "00010000000000000000000000000001", "20010db8000000000000000000000001", "20010db8000000000001000000000001",
        "20010000000000010000000000000001", "00010000000200030004000500060007", "00010002000300040005000600070008",
        "ffffffffffffffffffffffffffffffff", "fe800000000000000000000000000001", "00000000000000000000ffff01020304",
        "00000000000000000000000001020304", "0000000000000000ffff000001020304", "0064ff9b000000000000000001020304",
        "00000000000000000000000000000100", "00000000000000000000fffe01020304", "00000000000000000001000000000000",
        "20010db8abcd00120000000000000000", "fe8000000000000000005efe01020304", "fe8000000000000002005efe01020304",
        "20010000abcdef01000000000000ffff", "00000000000000000000ffff00000000", "00000000000000000000000000010000",
        "00000000000000000000000000000002", "00000000000000000000000000000102", "000000000000000000000000ffff0102",
        "00000000000000000000ffff00000001", "ff020000000000000000000000000001", "00000000000000010000000000000000",
        "0001000000000000000000000000ffff", "00000000000000000000000100000000", "0000000000000000000000000000ffff",
        "0000000000000000000000010000ffff", "00010000000000020000000000000003", "00000001000000000000000000000000",
        /* round 2 */
        "0000000000000000ffff000000000001", "fe8000000000000000005efe00000001", "20010db80000000000005efe01020304",
        "fe8000000000000001005efe01020304", "fe8000000000000003005efe01020304", "00000000000000000000ffff00010002",
        "00010000000000000000ffff01020304", "000000000000000000005efe01020304", "0000000000000000ffff000000010000",
        "0000000000000000ffff0000ffffffff", "fe8000000000000000005efe00010000", "00000000000000000000000000010002",
        "00000000000000000000000000000000", "00000000000000000001000000000001",
    };
    static const ULONG v4a[] = {0, 0x01020304, 0x7f000001, 0xffffffff, 0x0a000002, 0xc0a80164};
    static const char *v4s[] = {
        "1.2.3.4", "1.2.3.4:80", "1.2.3", "1.2", "1", "0x7f.1", "010.0.0.1", "0177.0.0.1", "256.1.1.1",
        "1.2.3.4.5", "1.2.3.", " 1.2.3.4", "1.2.3.4 ", "", "4294967295", "4294967296", "0x100.1", "1..2.3",
        "1.2.3.04", "1.2.3.09", "0x", "abc", "1.2.3.4/24", "1.2.3.4:0", "1.2.3.4:65535", "1.2.3.4:65536",
        "1.2.3.4:", "[1.2.3.4]:80", "1.2.3.4:80x", "1.2.3.4:0x50", "1.2.3.4:080", "0X7F.0.0.1", "1.2.65535",
        "1.16777215", "1.2.3.255", "255.255.255.255", "00000000001.2.3.4", "0x0000001.2.3.4", "1.2.3.4%5",
        "1.2.3.4:-1", "1.2.3.4: 80", "1.2.3.4:80:90",
        /* round 2 */
        "1.2.3.4:00", "1.2.3.4:010", "1.2.3.4:0x0", "1.2.3.4:0x", "1.2.3.4:1", "1.2.3.4:07", "1.2.3.4:0x10000",
        "1.2.3.4:0xffff", "1.2.3.4:0XFF", "1.2.3.4:1a", "1.2.3.4:08", "1.256.3.4", "1.2.3.4a", "0x7fg", "1.0x2.3.4",
        "08", "0", "00", "0.0.0.0", ".1.2.3", "1.2.3.4.", "0xffffffff", "0x100000000", "037777777777",
        "040000000000", "1.2.0x3", "1.2.3.0x", "0x.1.2.3", "1.2.3.4:65535 ", "1.2.3.4:8a", "1.2.3.4:0x1g",
        "1.2.3.4:4294967376", "1.2.3.4:99999999999",
    };
    static const char *v6s[] = {
        "::", "::1", "1::", "1:2:3:4:5:6:7:8", "1:2:3:4:5:6:7:8:9", "1::2::3", "::ffff:1.2.3.4", "::1.2.3.4",
        "fe80::1%5", "[::1]", "::1]", "FFFF::", "1:2:3:4:5:6:7::", "1:2:3:4:5:6::7:8", "1:2:3:4:5:6:7::8",
        "1:2:3:4:5:6:1.2.3.4", "12345::", "g::", ":1::", "1::2:", "", ":::", "1:2:3:4:5:6:7:8%1", "::1 ",
        "0:0:0:0:0:0:0:0", "1:2:3:4:5:6:7:1.2.3.4", "::1.2.3", "::01.2.3.4", "::1.2.3.256", "fe80::1%",
        "a:b:c:d:e:f:a:b", "[::1]:80", "[fe80::1%5]:443", "[fe80::1%5]", "[::1]:", "[::1]:65536", "[::1]:0x50",
        "::1%abc", "fe80::1%4294967295", "fe80::1%4294967296", " ::1", "[::1]x", "[::1]:80 ", "::1:80",
        "1:2:3:4:5:6:7:8:", "::ffff:0x7f.1", "::ffff:1.2", "1::2%0", "[1::2%0]:0", "0001:0002::", "00001::",
        "1:2:3:4:5::1.2.3.4", "::1.2.3.4:80", "[::1.2.3.4]:80", "[::1]:080", "fe80::1%05", "::1/64",
        /* round 2 */
        "::2:3:4:5:6:7:8", "1::3:4:5:6:7:8", "::1:2:3:4:5:6:7:8", "::2:3:4:5:6:7:1.2.3.4", "1:2:3:4:5:6:7:8::",
        "1:2:3:4:5:6:7::1.2.3.4", "::a.1.2.3", "::1.2.3.4.5", "::256.1.2.3", "::1.2.3.04", "::1.2.3.08",
        "::1..2.3", "::ffff:1.2.3.4%5", "[::ffff:1.2.3.4%5]:80", "::0x1", "0x1::", "::0x12:3", "::x1", "1:0x:2",
        "[::1]:00", "[::1]:010", "[::1]:0x0", "[::1]:0x", "[::1]:0", "[::1]:65535", "[::1]:0xffff", "[::1]:0x10000",
        "[::1]:1a", "[::1]:-1", "[::1]%5", "[::1%5", "[::1%]", "[::1%5]", "[::1", "[]", "[::1]]", "fe80::1%5%6",
        "fe80::1%0x5", "fe80::1%-1", "fe80::1%5 ", "fe80::1%5]", "::1.2.3.4x", "::1.2.3.4%5", "1:2:3:4:5:6:7:8.1",
        "::ffff:01.02.03.04", "::ffff:1.2.3.0377", "ABCD:EF::", "0:0:0:0:0:0:0:0:0", "1:2:3:4:5:6:7:", "::12345",
        "1:2::3:4:5:6:7:8", "[[::1]]", "[ ::1]", "1.2.3.4", "::1%4294967295", "::1%99999999999",
    };
    int i;
    nt = GetModuleHandleA("ntdll.dll");
    for (i = 0; i < (int)(sizeof v4a / sizeof v4a[0]); i++) {
        char tag[16];
        sprintf(tag, "%08lx", v4a[i]);
        v4_to_string(tag, v4a[i]);
    }
    v4_to_string_nulls();
    for (i = 0; i < (int)(sizeof v6 / sizeof v6[0]); i++) v6_to_string(v6[i]);
    v6_to_string_nulls();
    for (i = 0; i < (int)(sizeof v4s / sizeof v4s[0]); i++) v4_from(v4s[i]);
    for (i = 0; i < (int)(sizeof v6s / sizeof v6s[0]); i++) v6_from(v6s[i]);
}

/* ---- Round r1642 (#1642, #1643, #1644): `iphlp1614.exe r1642` ----
 * The protocol statistics (GetIp/Tcp/Udp/IcmpStatistics(Ex)): sizes, the
 * family argument, errors, which fields are settings (printed) and which
 * counters (0 or "+"), the counts against the tables; GetAddrInfoExW
 * synchronous, with an event and with a completion routine, and
 * GetAddrInfoExCancel (NULL, no handle, a handle that is none, one of a
 * lookup done, one under way); IPv6 routes (the AF_INET6 forward table's
 * rows, GetBestRoute2 of more IPv6 and v4-mapped destinations). */
#include <ws2tcpip.h>
#include <stdlib.h>

/* The DWORDs of a statistics structure: those of `raw` (indexes) as they
 * are, the rest 0 or "+". */
static void dwords(const char *tag, const void *p, unsigned n, const unsigned *raw, unsigned nraw)
{
    const DWORD *d = (const DWORD *)p;
    unsigned i, j;
    printf("%s", tag);
    for (i = 0; i < n; i++) {
        int keep = 0;
        for (j = 0; j < nraw; j++) keep |= raw[j] == i;
        if (keep) printf(" [%u]=%lu", i, d[i]);
        else printf(" [%u]=%s", i, d[i] ? "+" : "0");
    }
    printf("\n");
}

static int touched(const void *p, unsigned n)
{
    const UCHAR *b = (const UCHAR *)p;
    unsigned i;
    for (i = 0; i < n; i++)
        if (b[i] != 0xCC) return 1;
    return 0;
}

typedef ULONG (WINAPI *stat_ex_t)(void *, ULONG);
typedef ULONG (WINAPI *stat_t)(void *);

static void stat_call(const char *name, unsigned size, const unsigned *raw, unsigned nraw, int ex, ULONG family, int null)
{
    HMODULE ip = GetModuleHandleA("iphlpapi.dll");
    FARPROC f = GetProcAddress(ip, name);
    static UCHAR buf[4096];
    ULONG e = 0;
    DWORD code = 0;
    int ok = 1;
    char tag[96];
    if (!f) {
        printf("stat %s missing\n", name);
        return;
    }
    memset(buf, 0xCC, sizeof buf);
    SetLastError(0xBEEF);
    __try {
        e = ex ? ((stat_ex_t)f)(null ? NULL : buf, family) : ((stat_t)f)(null ? NULL : buf);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        ok = 0;
    }
    sprintf(tag, "stat %s%s fam%lu", name, null ? " null" : "", ex ? family : 0);
    if (!ok) {
        printf("%s fault=0x%08lx\n", tag, code);
        return;
    }
    printf("%s ret=%lu lasterr=0x%lx touched=%d past=%d\n", tag, e, GetLastError(), touched(buf, size),
           touched(buf + size, 64));
    if (e == 0 && !null) dwords(tag, buf, size / 4, raw, nraw);
}

static ULONG count_table(const char *what, ULONG family)
{
    ULONG n = 0;
    if (strcmp(what, "ipif") == 0) {
        PMIB_IPINTERFACE_TABLE t;
        if (GetIpInterfaceTable((ADDRESS_FAMILY)family, &t) == 0) { n = t->NumEntries; FreeMibTable(t); }
    } else if (strcmp(what, "unicast") == 0) {
        PMIB_UNICASTIPADDRESS_TABLE t;
        if (GetUnicastIpAddressTable((ADDRESS_FAMILY)family, &t) == 0) { n = t->NumEntries; FreeMibTable(t); }
    } else if (strcmp(what, "routes") == 0) {
        PMIB_IPFORWARD_TABLE2 t;
        if (GetIpForwardTable2((ADDRESS_FAMILY)family, &t) == 0) { n = t->NumEntries; FreeMibTable(t); }
    } else if (strcmp(what, "iftable") == 0) {
        PMIB_IF_TABLE2 t;
        if (GetIfTable2(&t) == 0) { n = t->NumEntries; FreeMibTable(t); }
    }
    return n;
}

static void statistics(void)
{
    static const unsigned ip_raw[] = {0, 1, 13, 20, 21, 22};
    static const unsigned tcp_raw[] = {0, 1, 2, 3};
    static const ULONG fams[] = {AF_INET, AF_INET6, AF_UNSPEC, 99, 3};
    unsigned i;
    printf("stat sizeof ipstats=%u tcpstats=%u udpstats=%u icmp=%u icmpstats=%u icmp_ex=%u icmpstats_ex=%u\n",
           (unsigned)sizeof(MIB_IPSTATS), (unsigned)sizeof(MIB_TCPSTATS), (unsigned)sizeof(MIB_UDPSTATS),
           (unsigned)sizeof(MIB_ICMP), (unsigned)sizeof(MIBICMPSTATS), (unsigned)sizeof(MIB_ICMP_EX),
           (unsigned)sizeof(MIBICMPSTATS_EX));
    printf("stat off ip NumIf=%u tcp NumConns=%u udp NumAddrs=%u icmp_ex out=%u types=%u\n",
           (unsigned)offsetof(MIB_IPSTATS, dwNumIf), (unsigned)offsetof(MIB_TCPSTATS, dwNumConns),
           (unsigned)offsetof(MIB_UDPSTATS, dwNumAddrs), (unsigned)offsetof(MIB_ICMP_EX, icmpOutStats),
           (unsigned)offsetof(MIBICMPSTATS_EX, rgdwTypeCount));
    for (i = 0; i < sizeof fams / sizeof fams[0]; i++) {
        stat_call("GetIpStatisticsEx", sizeof(MIB_IPSTATS), ip_raw, 6, 1, fams[i], 0);
        stat_call("GetTcpStatisticsEx", sizeof(MIB_TCPSTATS), tcp_raw, 4, 1, fams[i], 0);
        stat_call("GetUdpStatisticsEx", sizeof(MIB_UDPSTATS), NULL, 0, 1, fams[i], 0);
        stat_call("GetIcmpStatisticsEx", sizeof(MIB_ICMP_EX), NULL, 0, 1, fams[i], 0);
    }
    stat_call("GetIpStatisticsEx", sizeof(MIB_IPSTATS), ip_raw, 6, 1, AF_INET, 1);
    stat_call("GetTcpStatisticsEx", sizeof(MIB_TCPSTATS), tcp_raw, 4, 1, AF_INET, 1);
    stat_call("GetUdpStatisticsEx", sizeof(MIB_UDPSTATS), NULL, 0, 1, AF_INET, 1);
    stat_call("GetIcmpStatisticsEx", sizeof(MIB_ICMP_EX), NULL, 0, 1, AF_INET, 1);
    stat_call("GetIpStatisticsEx", sizeof(MIB_IPSTATS), ip_raw, 6, 1, 99, 1);
    stat_call("GetIpStatistics", sizeof(MIB_IPSTATS), ip_raw, 6, 0, 0, 0);
    stat_call("GetTcpStatistics", sizeof(MIB_TCPSTATS), tcp_raw, 4, 0, 0, 0);
    stat_call("GetUdpStatistics", sizeof(MIB_UDPSTATS), NULL, 0, 0, 0, 0);
    stat_call("GetIcmpStatistics", sizeof(MIB_ICMP), NULL, 0, 0, 0, 0);
    stat_call("GetIpStatistics", sizeof(MIB_IPSTATS), ip_raw, 6, 0, 0, 1);
    stat_call("GetTcpStatistics", sizeof(MIB_TCPSTATS), tcp_raw, 4, 0, 0, 1);
    stat_call("GetUdpStatistics", sizeof(MIB_UDPSTATS), NULL, 0, 0, 0, 1);
    stat_call("GetIcmpStatistics", sizeof(MIB_ICMP), NULL, 0, 0, 0, 1);
    /* The counts beside the tables they could come from. */
    for (i = 0; i < 2; i++) {
        ULONG f = i ? AF_INET6 : AF_INET;
        MIB_IPSTATS s;
        MIB_TCPSTATS t;
        MIB_UDPSTATS u;
        memset(&s, 0, sizeof s);
        memset(&t, 0, sizeof t);
        memset(&u, 0, sizeof u);
        GetIpStatisticsEx(&s, f);
        GetTcpStatisticsEx(&t, f);
        GetUdpStatisticsEx(&u, f);
        printf("stat counts fam%lu numif=%lu numaddr=%lu numroutes=%lu ipif=%lu unicast=%lu routes=%lu iftable=%lu\n", f,
               s.dwNumIf, s.dwNumAddr, s.dwNumRoutes, count_table("ipif", f), count_table("unicast", f),
               count_table("routes", f), count_table("iftable", f));
        if (f == AF_INET) {
            ULONG size = 0, estab = 0, rows = 0, udp = 0, k;
            PMIB_TCPTABLE tt;
            PMIB_UDPTABLE ut;
            GetTcpTable(NULL, &size, FALSE);
            tt = (PMIB_TCPTABLE)malloc(size + 4096);
            size += 4096;
            if (tt && GetTcpTable(tt, &size, FALSE) == 0) {
                rows = tt->dwNumEntries;
                for (k = 0; k < rows; k++) estab += tt->table[k].dwState == MIB_TCP_STATE_ESTAB;
            }
            free(tt);
            size = 0;
            GetUdpTable(NULL, &size, FALSE);
            ut = (PMIB_UDPTABLE)malloc(size + 4096);
            size += 4096;
            if (ut && GetUdpTable(ut, &size, FALSE) == 0) udp = ut->dwNumEntries;
            free(ut);
            printf("stat counts tcp curestab=%lu numconns=%lu table_estab=%lu table_rows=%lu udp numaddrs=%lu table=%lu\n",
                   t.dwCurrEstab, t.dwNumConns, estab, rows, u.dwNumAddrs, udp);
        }
    }
}

/* GetAddrInfoExW. */
static volatile LONG gCalls, gReturned;
static DWORD gMain, gRoutineThread, gRoutineErr, gRoutineBytes, gRoutineBefore;
static LPWSAOVERLAPPED gRoutineOv;
static ULONG_PTR gRoutineInternal, gRoutineHigh;

static void CALLBACK lookup_done(DWORD err, DWORD bytes, LPWSAOVERLAPPED ov)
{
    gRoutineThread = GetCurrentThreadId();
    gRoutineErr = err;
    gRoutineBytes = bytes;
    gRoutineOv = ov;
    gRoutineInternal = ov ? ov->Internal : 0xDEAD;
    gRoutineHigh = ov ? ov->InternalHigh : 0xDEAD;
    gRoutineBefore = !gReturned;
    InterlockedIncrement(&gCalls);
}

static const char *ptr_class(const void *p, const void *sentinel)
{
    if (p == NULL) return "null";
    if (p == sentinel) return "unchanged";
    return "set";
}

static void show_ex(const char *tag, const ADDRINFOEXW *r, const WCHAR *asked)
{
    int i;
    for (i = 0; r && i < 16; r = r->ai_next, i++) {
        const char *canon = "null";
        char prov[64] = "null";
        printf("%s[%d] flags=0x%x family=%d socktype=%d protocol=%d addrlen=%u", tag, i, r->ai_flags, r->ai_family,
               r->ai_socktype, r->ai_protocol, (unsigned)r->ai_addrlen);
        if (r->ai_canonname) {
            if (wcscmp(r->ai_canonname, L"localhost") == 0) canon = "localhost";
            else if (asked && wcscmp(r->ai_canonname, asked) == 0) canon = "asked";
            else canon = "other";
        }
        if (r->ai_provider) {
            const GUID *g = r->ai_provider;
            sprintf(prov, "%08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x", g->Data1, g->Data2, g->Data3, g->Data4[0],
                    g->Data4[1], g->Data4[2], g->Data4[3], g->Data4[4], g->Data4[5], g->Data4[6], g->Data4[7]);
        }
        printf(" canon=%s blob=%s bloblen=%u provider=%s", canon, r->ai_blob ? "set" : "null", (unsigned)r->ai_bloblen,
               prov);
        if (r->ai_addr && (r->ai_family == AF_INET || r->ai_family == AF_INET6)) {
            SOCKADDR_INET s;
            memset(&s, 0, sizeof s);
            memcpy(&s, r->ai_addr, r->ai_family == AF_INET ? sizeof(SOCKADDR_IN) : sizeof(SOCKADDR_IN6));
            sa("addr", &s);
            if (r->ai_family == AF_INET6 && s.Ipv6.sin6_scope_id == 0) printf(":scope0");
        } else {
            printf(" addr=%s", r->ai_addr ? "other" : "null");
        }
        printf("\n");
    }
    if (r) printf("%s more\n", tag);
}

/* A synchronous lookup: (name, service, namespace, hints?, family, flags,
 * socktype, timeout?, handle?, no result pointer?). */
static void ex_sync(const char *tag, const WCHAR *name, const WCHAR *service, DWORD ns, int hints, int family, int flags,
                    int socktype, int timeout, int handle, int no_result)
{
    ADDRINFOEXW h, *res = (ADDRINFOEXW *)(ULONG_PTR)0x1234;
    HANDLE hd = (HANDLE)(ULONG_PTR)0x5678;
    struct timeval tv = {1, 0};
    INT e = 0;
    DWORD code = 0;
    int ok = 1;
    memset(&h, 0, sizeof h);
    h.ai_family = family;
    h.ai_flags = flags;
    h.ai_socktype = socktype;
    WSASetLastError(0xBEEF);
    __try {
        e = GetAddrInfoExW(name, service, ns, NULL, hints ? &h : NULL, no_result ? NULL : &res, timeout ? &tv : NULL, NULL,
                           NULL, handle ? &hd : NULL);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        ok = 0;
    }
    if (!ok) {
        printf("exsync %s fault=0x%08lx\n", tag, code);
        return;
    }
    printf("exsync %s ret=%d lasterr=%d result=%s handle=%s\n", tag, e, WSAGetLastError(),
           no_result ? "-" : ptr_class(res, (void *)(ULONG_PTR)0x1234), ptr_class(hd, (void *)(ULONG_PTR)0x5678));
    if (e == 0 && !no_result) {
        char t[64];
        sprintf(t, "exsync %s", tag);
        show_ex(t, res, name);
        FreeAddrInfoExW(res);
    }
}

static void wait_calls(LONG want, DWORD ms)
{
    DWORD start = GetTickCount();
    while (gCalls < want && GetTickCount() - start < ms) SleepEx(20, TRUE);
}

static void routine_line(const char *tag, const WSAOVERLAPPED *ov)
{
    if (!gCalls) {
        printf("%s routine=none\n", tag);
        return;
    }
    printf("%s routine calls=%ld thread=%s before_return=%lu err=%lu bytes=%lu ov=%s internal=0x%lx high=0x%lx\n", tag,
           gCalls, gRoutineThread == gMain ? "same" : "other", gRoutineBefore, gRoutineErr, gRoutineBytes,
           gRoutineOv == ov ? "same" : (gRoutineOv ? "other" : "null"), (ULONG)gRoutineInternal, (ULONG)gRoutineHigh);
}

/* An overlapped lookup: with an event (`event`), a routine (`routine`);
 * `cancel`: cancelled at once; `sleep`: a plain Sleep first, to see
 * whether the routine needs an alertable wait. */
static void ex_async(const char *tag, const WCHAR *name, int family, int event, int routine, int cancel, int sleep,
                     int handle, int no_result)
{
    WSAOVERLAPPED ov;
    ADDRINFOEXW h, *res = (ADDRINFOEXW *)(ULONG_PTR)0x1234;
    HANDLE hd = (HANDLE)(ULONG_PTR)0x5678, ev = event ? WSACreateEvent() : NULL;
    INT e, c = 0, ce = 0, r;
    DWORD code = 0;
    int ok = 1, raced = 0;
    memset(&ov, 0, sizeof ov);
    memset(&h, 0, sizeof h);
    ov.hEvent = ev;
    h.ai_family = family;
    gCalls = 0;
    gReturned = 0;
    WSASetLastError(0xBEEF);
    __try {
        e = GetAddrInfoExW(name, NULL, NS_ALL, NULL, &h, no_result ? NULL : &res, NULL, &ov,
                           routine ? lookup_done : NULL, handle ? &hd : NULL);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        ok = 0;
        e = 0;
    }
    gReturned = 1;
    if (!ok) {
        printf("exasync %s fault=0x%08lx\n", tag, code);
        return;
    }
    printf("exasync %s ret=%d lasterr=%d result=%s handle=%s internal=0x%lx high=0x%lx event=%s\n", tag, e,
           WSAGetLastError(), no_result ? "-" : ptr_class(res, (void *)(ULONG_PTR)0x1234),
           ptr_class(hd, (void *)(ULONG_PTR)0x5678), (ULONG)ov.Internal, (ULONG)ov.InternalHigh,
           ev ? (WaitForSingleObject(ev, 0) == 0 ? "set" : "unset") : "none");
    if (cancel && handle) {
        raced = gCalls != 0;
        WSASetLastError(0xBEEF);
        c = GetAddrInfoExCancel(&hd);
        ce = WSAGetLastError();
        printf("exasync %s cancel ret=%d lasterr=%d raced=%d internal=0x%lx\n", tag, c, ce, raced, (ULONG)ov.Internal);
    }
    if (sleep && routine) {
        Sleep(1500);
        printf("exasync %s after_plain_sleep calls=%ld\n", tag, gCalls);
    }
    if (routine) {
        wait_calls(1, 10000);
        Sleep(100);
        routine_line(tag, &ov);
    }
    if (ev) {
        DWORD w = WaitForSingleObject(ev, routine ? 0 : 10000);
        printf("exasync %s event_wait=0x%lx\n", tag, w);
    } else if (!routine) {
        DWORD start = GetTickCount();
        while (ov.Internal == 0x103 && GetTickCount() - start < 10000) Sleep(20);
    }
    WSASetLastError(0xBEEF);
    r = GetAddrInfoExOverlappedResult(&ov);
    printf("exasync %s overlapped_result=%d lasterr=%d internal=0x%lx high=0x%lx result=%s\n", tag, r, WSAGetLastError(),
           (ULONG)ov.Internal, (ULONG)ov.InternalHigh, no_result ? "-" : ptr_class(res, (void *)(ULONG_PTR)0x1234));
    if (!no_result && res && res != (ADDRINFOEXW *)(ULONG_PTR)0x1234) {
        char t[64];
        sprintf(t, "exasync %s", tag);
        if (r == 0) show_ex(t, res, name);
        FreeAddrInfoExW(res);
    }
    if (handle && hd != (HANDLE)(ULONG_PTR)0x5678) {
        WSASetLastError(0xBEEF);
        c = GetAddrInfoExCancel(&hd);
        printf("exasync %s cancel_after ret=%d lasterr=%d\n", tag, c, WSAGetLastError());
    }
    if (ev) WSACloseEvent(ev);
}

static void addrinfo_ex(void)
{
    WCHAR unique[96];
    HANDLE hd;
    INT c;
    gMain = GetCurrentThreadId();
#define O(f) (unsigned)offsetof(ADDRINFOEXW, f)
    printf("exsizeof addrinfoexw=%u overlapped=%u flags=%u family=%u socktype=%u protocol=%u addrlen=%u canonname=%u addr=%u blob=%u bloblen=%u provider=%u next=%u\n",
           (unsigned)sizeof(ADDRINFOEXW), (unsigned)sizeof(WSAOVERLAPPED), O(ai_flags), O(ai_family), O(ai_socktype),
           O(ai_protocol), O(ai_addrlen), O(ai_canonname), O(ai_addr), O(ai_blob), O(ai_bloblen), O(ai_provider),
           O(ai_next));
#undef O
    ex_sync("localhost4", L"localhost", NULL, NS_ALL, 1, AF_INET, 0, 0, 0, 0, 0);
    ex_sync("localhost", L"localhost", NULL, NS_ALL, 1, AF_UNSPEC, 0, 0, 0, 0, 0);
    ex_sync("localhost_nohints", L"localhost", NULL, NS_ALL, 0, 0, 0, 0, 0, 0, 0);
    ex_sync("localhost_dns", L"localhost", NULL, NS_DNS, 1, AF_INET, 0, 0, 0, 0, 0);
    ex_sync("localhost_ns99", L"localhost", NULL, 99, 1, AF_INET, 0, 0, 0, 0, 0);
    ex_sync("localhost_canon", L"localhost", NULL, NS_ALL, 1, AF_INET, AI_CANONNAME, 0, 0, 0, 0);
    ex_sync("localhost_stream", L"localhost", L"80", NS_ALL, 1, AF_INET, 0, SOCK_STREAM, 0, 0, 0);
    ex_sync("localhost_http", L"localhost", L"http", NS_ALL, 1, AF_INET, 0, SOCK_STREAM, 0, 0, 0);
    ex_sync("localhost_badservice", L"localhost", L"nosuchservice", NS_ALL, 1, AF_INET, 0, 0, 0, 0, 0);
    ex_sync("localhost_v6", L"localhost", NULL, NS_ALL, 1, AF_INET6, 0, 0, 0, 0, 0);
    ex_sync("localhost_f99", L"localhost", NULL, NS_ALL, 1, 99, 0, 0, 0, 0, 0);
    ex_sync("numeric", L"127.0.0.1", L"443", NS_ALL, 1, AF_UNSPEC, 0, 0, 0, 0, 0);
    ex_sync("numeric_canon", L"127.0.0.1", NULL, NS_ALL, 1, AF_UNSPEC, AI_CANONNAME, 0, 0, 0, 0);
    ex_sync("numeric_v6", L"::1", NULL, NS_ALL, 1, AF_UNSPEC, 0, 0, 0, 0, 0);
    ex_sync("nullname", NULL, L"80", NS_ALL, 1, AF_INET, 0, 0, 0, 0, 0);
    ex_sync("nullname_passive", NULL, L"80", NS_ALL, 1, AF_INET, AI_PASSIVE, 0, 0, 0, 0);
    ex_sync("nullboth", NULL, NULL, NS_ALL, 1, AF_INET, 0, 0, 0, 0, 0);
    ex_sync("nosuch", L"otw1643-nosuch.invalid", NULL, NS_ALL, 1, AF_UNSPEC, 0, 0, 0, 0, 0);
    ex_sync("noresult", L"localhost", NULL, NS_ALL, 1, AF_INET, 0, 0, 0, 0, 1);
    ex_sync("timeout_sync", L"localhost", NULL, NS_ALL, 1, AF_INET, 0, 0, 1, 0, 0);
    ex_sync("handle_sync", L"localhost", NULL, NS_ALL, 1, AF_INET, 0, 0, 0, 1, 0);

    WSASetLastError(0xBEEF);
    __try {
        c = GetAddrInfoExCancel(NULL);
        printf("excancel null ret=%d lasterr=%d\n", c, WSAGetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("excancel null fault=0x%08lx\n", GetExceptionCode());
    }
    hd = NULL;
    WSASetLastError(0xBEEF);
    c = GetAddrInfoExCancel(&hd);
    printf("excancel zero ret=%d lasterr=%d\n", c, WSAGetLastError());
    hd = (HANDLE)(ULONG_PTR)0x12345678;
    WSASetLastError(0xBEEF);
    __try {
        c = GetAddrInfoExCancel(&hd);
        printf("excancel bogus ret=%d lasterr=%d\n", c, WSAGetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("excancel bogus fault=0x%08lx\n", GetExceptionCode());
    }

    ex_async("event_localhost", L"localhost", AF_INET, 1, 0, 0, 0, 1, 0);
    ex_async("event_numeric", L"127.0.0.1", AF_UNSPEC, 1, 0, 0, 0, 1, 0);
    ex_async("event_nosuch", L"otw1643-nosuch.invalid", AF_UNSPEC, 1, 0, 0, 0, 1, 0);
    ex_async("noevent_localhost", L"localhost", AF_INET, 0, 0, 0, 0, 1, 0);
    ex_async("routine_localhost", L"localhost", AF_INET, 0, 1, 0, 1, 1, 0);
    ex_async("routine_event_localhost", L"localhost", AF_INET, 1, 1, 0, 0, 1, 0);
    ex_async("routine_nosuch", L"otw1643-nosuch.invalid", AF_UNSPEC, 0, 1, 0, 0, 1, 0);
    ex_async("routine_nohandle", L"localhost", AF_INET, 0, 1, 0, 0, 0, 0);
    ex_async("routine_noresult", L"localhost", AF_INET, 0, 1, 0, 0, 1, 1);
    swprintf(unique, 96, L"otw1643-a%lu-%lu.example.com", GetTickCount(), GetCurrentProcessId());
    ex_async("cancel_routine", unique, AF_UNSPEC, 0, 1, 1, 0, 1, 0);
    swprintf(unique, 96, L"otw1643-b%lu-%lu.example.com", GetTickCount(), GetCurrentProcessId());
    ex_async("cancel_routine_event", unique, AF_UNSPEC, 1, 1, 1, 0, 1, 0);
    swprintf(unique, 96, L"otw1643-c%lu-%lu.example.com", GetTickCount(), GetCurrentProcessId());
    ex_async("cancel_event", unique, AF_UNSPEC, 1, 0, 1, 0, 1, 0);
    swprintf(unique, 96, L"otw1643-d%lu-%lu.example.com", GetTickCount(), GetCurrentProcessId());
    ex_async("cancel_noevent", unique, AF_UNSPEC, 0, 0, 1, 0, 1, 0);
    ex_async("cancel_done_localhost", L"localhost", AF_INET, 1, 0, 1, 0, 1, 0);
    {
        /* A routine without an OVERLAPPED; a timeout with one. */
        ADDRINFOEXW h, *res = NULL;
        WSAOVERLAPPED ov;
        struct timeval tv = {5, 0};
        INT e;
        memset(&h, 0, sizeof h);
        h.ai_family = AF_INET;
        WSASetLastError(0xBEEF);
        e = GetAddrInfoExW(L"localhost", NULL, NS_ALL, NULL, &h, &res, NULL, NULL, lookup_done, NULL);
        printf("exmisc routine_no_overlapped ret=%d lasterr=%d result=%s\n", e, WSAGetLastError(), res ? "set" : "null");
        if (e == 0 && res) FreeAddrInfoExW(res);
        res = NULL;
        memset(&ov, 0, sizeof ov);
        ov.hEvent = WSACreateEvent();
        WSASetLastError(0xBEEF);
        e = GetAddrInfoExW(L"localhost", NULL, NS_ALL, NULL, &h, &res, &tv, &ov, NULL, NULL);
        printf("exmisc timeout_overlapped ret=%d lasterr=%d\n", e, WSAGetLastError());
        if (e == WSA_IO_PENDING) {
            WaitForSingleObject(ov.hEvent, 10000);
            printf("exmisc timeout_overlapped result=%d\n", GetAddrInfoExOverlappedResult(&ov));
        }
        if (res) FreeAddrInfoExW(res);
        WSACloseEvent(ov.hEvent);
        WSASetLastError(0xBEEF);
        __try {
            e = GetAddrInfoExOverlappedResult(NULL);
            printf("exmisc overlapped_result_null ret=%d lasterr=%d\n", e, WSAGetLastError());
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("exmisc overlapped_result_null fault=0x%08lx\n", GetExceptionCode());
        }
        memset(&ov, 0, sizeof ov);
        ov.Internal = 0x103;
        printf("exmisc overlapped_result_pending ret=%d\n", GetAddrInfoExOverlappedResult(&ov));
        ov.Internal = 0xC0000120;
        printf("exmisc overlapped_result_cancelled_status ret=%d\n", GetAddrInfoExOverlappedResult(&ov));
        ov.Internal = 11001;
        printf("exmisc overlapped_result_11001 ret=%d\n", GetAddrInfoExOverlappedResult(&ov));
    }
}

/* IPv6 routes (#1644): the AF_INET6 table's rows, more destinations. */
static SOCKADDR_INET mapped(ULONG a)
{
    char hex[40];
    sprintf(hex, "00000000000000000000ffff%08lx", a);
    return in6(hex, 0);
}

static void routes6(void)
{
    PMIB_IPFORWARD_TABLE2 t;
    SOCKADDR_INET d, s;
    ULONG i;
    if (GetIpForwardTable2(AF_INET6, &t) == 0) {
        printf("fwd6 count=%lu\n", t->NumEntries);
        for (i = 0; i < t->NumEntries; i++) {
            char name[32];
            sprintf(name, "fwd6[%lu]", i);
            route(name, &t->Table[i]);
        }
        FreeMibTable(t);
    }
    if (GetIpForwardTable2(AF_UNSPEC, &t) == 0) {
        ULONG first6 = t->NumEntries, last4 = 0;
        for (i = 0; i < t->NumEntries; i++) {
            if (t->Table[i].DestinationPrefix.Prefix.si_family == AF_INET6 && first6 == t->NumEntries) first6 = i;
            if (t->Table[i].DestinationPrefix.Prefix.si_family == AF_INET) last4 = i;
        }
        printf("fwdunspec v4_before_v6=%d\n", last4 < first6);
        FreeMibTable(t);
    }
    d = mapped(0x7f000001); best("r6 mapped_loopback", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(gA); best("r6 mapped_own", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(gG); best("r6 mapped_gateway", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(0xFFFFFFFF); best("r6 mapped_bcast", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(0xE0000001); best("r6 mapped_mcast", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(0); best("r6 mapped_any", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(0x08080808); d.Ipv6.sin6_port = htons(443); best("r6 mapped_port", NULL, 0, NULL, &d, 0, 0, 0);
    d = mapped(0x08080808); best("r6 mapped_cardindex", NULL, gCard, NULL, &d, 0, 0, 0);
    best("r6 mapped_loopindex", NULL, gLoop, NULL, &d, 0, 0, 0);
    s = mapped(gA); best("r6 mapped_src_mapped_own", NULL, 0, &s, &d, 0, 0, 0);
    s = in4(gA); best("r6 mapped_src_v4_own", NULL, 0, &s, &d, 0, 0, 0);
    s = in6("00000000000000000000000000000001", 0); best("r6 mapped_src_v6loop", NULL, 0, &s, &d, 0, 0, 0);
    d = in6("00000000000000000000000008080808", 0); best("r6 compat", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("00000000000000000000000000000000", 0); best("r6 unspecified", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("ff020000000000000000000000000001", 0); best("r6 mcast_ll", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("ff050000000000000000000000000002", 0); best("r6 mcast_site", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("00000000000000000000000000000001", 0); best("r6 loop_loopindex", NULL, gLoop, NULL, &d, 0, 0, 0);
    best("r6 loop_cardindex", NULL, gCard, NULL, &d, 0, 0, 0);
    s = in6("00000000000000000000000000000001", 0); best("r6 loop_src_loop", NULL, 0, &s, &d, 0, 0, 0);
    d = in6("00000000000000000000000000000001", gLoop); best("r6 loop_scoped", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("fe800000000000000000000000000001", gCard); best("r6 ll_scope_card", NULL, 0, NULL, &d, 0, 0, 0);
    d = in6("fe800000000000000000000000000001", 0); best("r6 ll_cardindex", NULL, gCard, NULL, &d, 0, 0, 0);
    best("r6 ll_loopindex", NULL, gLoop, NULL, &d, 0, 0, 0);
    d = in6("fe800000000000000000000000000001", 0x7fff1234); best("r6 ll_badscope", NULL, 0, NULL, &d, 0, 0, 0);
}

static void round1642(void)
{
    statistics();
    addrinfo_ex();
    routes6();
}

int main(int argc, char **argv)
{
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    setvbuf(stdout, NULL, _IONBF, 0);
    layouts();
    learn();
    if (argc >= 2 && strcmp(argv[1], "r1642") == 0) {
        round1642();
        return 0;
    }
    if (argc < 2 || strcmp(argv[1], "text") != 0) {
        net_table("fresh", AF_INET);
        routes();
        neighbours();
        compartments();
    }
    if (argc < 2 || strcmp(argv[1], "net") != 0) text_forms();
    return 0;
}
