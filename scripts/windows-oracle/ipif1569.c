/* GetIpInterfaceTable, GetIpInterfaceEntry and InitializeIpInterfaceEntry
 * (#1569): MIB_IPINTERFACE_ROW's layout, the table's, what each family
 * gives and the shape of the runner's rows (never its LUIDs, indexes,
 * identifiers or names), what InitializeIpInterfaceEntry leaves in a row,
 * and the errors for bad arguments; and the errors a few neighbours give
 * for NULL out pointers.
 *
 * cl /nologo /W3 /MT ipif1569.c iphlpapi.lib ws2_32.lib
 */
#include <winsock2.h>
#include <ws2ipdef.h>
#include <iphlpapi.h>
#include <netioapi.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>

#define OFF(f) printf("off %s=%u\n", #f, (unsigned)offsetof(MIB_IPINTERFACE_ROW, f))

/* A call that may fault: its result, or "fault" and the exception code. */
#define TRY(tag, call) do { DWORD r_ = 0; int ok_ = 1; DWORD code_ = 0; \
    __try { r_ = (call); } __except (code_ = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) { ok_ = 0; } \
    if (ok_) printf("%s ret=%lu\n", tag, r_); else printf("%s fault=0x%08lx\n", tag, code_); } while (0)

static void row_shape(const char *tag, const MIB_IPINTERFACE_ROW *r)
{
    int i, zones = 0;
    /* Each zone: "i" when it is the interface's index, else its value. */
    printf("%s zones=", tag);
    for (i = 0; i < ScopeLevelCount; i++) {
        if (r->ZoneIndices[i]) zones |= 1 << i;
        if (r->ZoneIndices[i] == r->InterfaceIndex && r->InterfaceIndex != 0) printf("%si", i ? "," : "");
        else printf("%s%lu", i ? "," : "", r->ZoneIndices[i]);
    }
    printf("\n");
    printf("%s family=%u iftype=%u loopback=%d maxreasm=%lu ident_nonzero=%d minra=%lu maxra=%lu"
           " adv=%u fwd=%u weaksend=%u weakrecv=%u automet=%u nud=%u managed=%u otherstateful=%u advdefault=%u"
           " rdb=%d dad=%lu basereach=%lu retrans=%lu pmtutimeout=%lu llbehavior=%d lltimeout=%lu"
           " zones_nonzero=0x%x site=%lu metric=%lu mtu=%lu connected=%u wake=%u nd=%u rd=%u reach=%lu"
           " txoff=0x%02x rxoff=0x%02x nodefault=%u\n",
           tag, r->Family, (unsigned)r->InterfaceLuid.Info.IfType, r->InterfaceLuid.Info.IfType == 24,
           r->MaxReassemblySize, r->InterfaceIdentifier != 0, r->MinRouterAdvertisementInterval,
           r->MaxRouterAdvertisementInterval, r->AdvertisingEnabled, r->ForwardingEnabled, r->WeakHostSend,
           r->WeakHostReceive, r->UseAutomaticMetric, r->UseNeighborUnreachabilityDetection,
           r->ManagedAddressConfigurationSupported, r->OtherStatefulConfigurationSupported,
           r->AdvertiseDefaultRoute, (int)r->RouterDiscoveryBehavior, r->DadTransmits, r->BaseReachableTime,
           r->RetransmitTime, r->PathMtuDiscoveryTimeout, (int)r->LinkLocalAddressBehavior,
           r->LinkLocalAddressTimeout, zones, r->SitePrefixLength, r->Metric, r->NlMtu, r->Connected,
           r->SupportsWakeUpPatterns, r->SupportsNeighborDiscovery, r->SupportsRouterDiscovery,
           r->ReachableTime, *(const unsigned char *)&r->TransmitOffload,
           *(const unsigned char *)&r->ReceiveOffload, r->DisableDefaultRoutes);
}

static void table(const char *tag, ADDRESS_FAMILY family)
{
    PMIB_IPINTERFACE_TABLE t = (PMIB_IPINTERFACE_TABLE)(ULONG_PTR)0x1234;
    DWORD err = 0;
    ULONG i;
    __try {
        err = GetIpInterfaceTable(family, &t);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("table %s fault=0x%08lx\n", tag, GetExceptionCode());
        return;
    }
    printf("table %s ret=%lu ptr_changed=%d\n", tag, err, t != (PMIB_IPINTERFACE_TABLE)(ULONG_PTR)0x1234);
    if (err != NO_ERROR) return;
    printf("table %s count=%lu table_to_row0=%u\n", tag, t->NumEntries,
           (unsigned)((char *)&t->Table[0] - (char *)t));
    for (i = 0; i < t->NumEntries; i++) {
        char name[64];
        sprintf(name, "row %s[%lu]", tag, i);
        row_shape(name, &t->Table[i]);
    }
    FreeMibTable(t);
}

static PMIB_IPINTERFACE_ROW find(PMIB_IPINTERFACE_TABLE t, ADDRESS_FAMILY family, int loopback)
{
    ULONG i;
    for (i = 0; i < t->NumEntries; i++)
        if (t->Table[i].Family == family && (t->Table[i].InterfaceLuid.Info.IfType == 24) == loopback)
            return &t->Table[i];
    return NULL;
}

static void entry(const char *tag, PMIB_IPINTERFACE_TABLE t, ADDRESS_FAMILY family, int loopback)
{
    PMIB_IPINTERFACE_ROW want = find(t, family, loopback);
    MIB_IPINTERFACE_ROW r;
    DWORD err;
    if (!want) {
        printf("entry %s none\n", tag);
        return;
    }
    /* By LUID. */
    InitializeIpInterfaceEntry(&r);
    r.Family = family;
    r.InterfaceLuid = want->InterfaceLuid;
    err = GetIpInterfaceEntry(&r);
    printf("entry %s luid ret=%lu same=%d\n", tag, err, err == 0 && memcmp(&r, want, sizeof r) == 0);
    /* By index alone. */
    InitializeIpInterfaceEntry(&r);
    r.Family = family;
    r.InterfaceIndex = want->InterfaceIndex;
    err = GetIpInterfaceEntry(&r);
    printf("entry %s index ret=%lu same=%d\n", tag, err, err == 0 && memcmp(&r, want, sizeof r) == 0);
    /* Family AF_UNSPEC. */
    InitializeIpInterfaceEntry(&r);
    r.Family = AF_UNSPEC;
    r.InterfaceLuid = want->InterfaceLuid;
    err = GetIpInterfaceEntry(&r);
    printf("entry %s unspec ret=%lu\n", tag, err);
    /* Family 99. */
    InitializeIpInterfaceEntry(&r);
    r.Family = 99;
    r.InterfaceLuid = want->InterfaceLuid;
    err = GetIpInterfaceEntry(&r);
    printf("entry %s family99 ret=%lu\n", tag, err);
    /* Unknown index. */
    InitializeIpInterfaceEntry(&r);
    r.Family = family;
    r.InterfaceIndex = 0x7fff1234;
    err = GetIpInterfaceEntry(&r);
    printf("entry %s badindex ret=%lu\n", tag, err);
    /* Neither. */
    InitializeIpInterfaceEntry(&r);
    r.Family = family;
    err = GetIpInterfaceEntry(&r);
    printf("entry %s neither ret=%lu\n", tag, err);
}

int main(void)
{
    MIB_IPINTERFACE_ROW r;
    unsigned i;
    PMIB_IPINTERFACE_TABLE t = NULL;
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    setvbuf(stdout, NULL, _IONBF, 0);

    printf("sizeof row=%u table=%u\n", (unsigned)sizeof(MIB_IPINTERFACE_ROW), (unsigned)sizeof(MIB_IPINTERFACE_TABLE));
    OFF(Family); OFF(InterfaceLuid); OFF(InterfaceIndex); OFF(MaxReassemblySize); OFF(InterfaceIdentifier);
    OFF(MinRouterAdvertisementInterval); OFF(MaxRouterAdvertisementInterval); OFF(AdvertisingEnabled);
    OFF(ForwardingEnabled); OFF(WeakHostSend); OFF(WeakHostReceive); OFF(UseAutomaticMetric);
    OFF(UseNeighborUnreachabilityDetection); OFF(ManagedAddressConfigurationSupported);
    OFF(OtherStatefulConfigurationSupported); OFF(AdvertiseDefaultRoute); OFF(RouterDiscoveryBehavior);
    OFF(DadTransmits); OFF(BaseReachableTime); OFF(RetransmitTime); OFF(PathMtuDiscoveryTimeout);
    OFF(LinkLocalAddressBehavior); OFF(LinkLocalAddressTimeout); OFF(ZoneIndices); OFF(SitePrefixLength);
    OFF(Metric); OFF(NlMtu); OFF(Connected); OFF(SupportsWakeUpPatterns); OFF(SupportsNeighborDiscovery);
    OFF(SupportsRouterDiscovery); OFF(ReachableTime); OFF(TransmitOffload); OFF(ReceiveOffload);
    OFF(DisableDefaultRoutes);

    memset(&r, 0xAB, sizeof r);
    InitializeIpInterfaceEntry(&r);
    printf("init");
    for (i = 0; i < sizeof r; i++) printf("%s%02x", i % 8 ? "" : " ", ((unsigned char *)&r)[i]);
    printf("\n");
    row_shape("init", &r);

    table("unspec", AF_UNSPEC);
    table("inet", AF_INET);
    table("inet6", AF_INET6);
    table("family99", 99);
    table("family1", 1);
    TRY("table null", GetIpInterfaceTable(AF_UNSPEC, NULL));
    TRY("table null99", GetIpInterfaceTable(99, NULL));
    TRY("entry null", GetIpInterfaceEntry(NULL));

    if (GetIpInterfaceTable(AF_UNSPEC, &t) == NO_ERROR) {
        entry("v4loop", t, AF_INET, 1);
        entry("v4card", t, AF_INET, 0);
        entry("v6loop", t, AF_INET6, 1);
        entry("v6card", t, AF_INET6, 0);
        FreeMibTable(t);
    }

    /* Neighbours' NULL out pointers. */
    TRY("GetUnicastIpAddressTable null", GetUnicastIpAddressTable(AF_UNSPEC, NULL));
    printf("GetUnicastIpAddressTable family99 ret=%lu\n", GetUnicastIpAddressTable(99, (PMIB_UNICASTIPADDRESS_TABLE *)&t));
    TRY("GetIpForwardTable2 null", GetIpForwardTable2(AF_UNSPEC, NULL));
    printf("GetIpForwardTable2 family99 ret=%lu\n", GetIpForwardTable2(99, (PMIB_IPFORWARD_TABLE2 *)&t));
    TRY("GetIfTable2 null", GetIfTable2(NULL));
    {
        PMIB_UNICASTIPADDRESS_TABLE u = NULL;
        PMIB_IPFORWARD_TABLE2 f = NULL;
        ULONG k, loop4 = 0, loop6 = 0, card4 = 0, card6 = 0;
        if (GetUnicastIpAddressTable(AF_UNSPEC, &u) == NO_ERROR) {
            printf("unicast sizeof row=%u off_luid=%u off_index=%u off_prefixorigin=%u off_prefixlen=%u off_dad=%u off_scope=%u off_time=%u table_to_row0=%u\n",
                   (unsigned)sizeof(MIB_UNICASTIPADDRESS_ROW), (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, InterfaceLuid),
                   (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, InterfaceIndex),
                   (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, PrefixOrigin),
                   (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, OnLinkPrefixLength),
                   (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, DadState),
                   (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, ScopeId),
                   (unsigned)offsetof(MIB_UNICASTIPADDRESS_ROW, CreationTimeStamp),
                   (unsigned)((char *)&u->Table[0] - (char *)u));
            for (k = 0; k < u->NumEntries; k++) {
                int lb = u->Table[k].InterfaceLuid.Info.IfType == 24;
                if (u->Table[k].Address.si_family == AF_INET) { if (lb) loop4++; else card4++; }
                else { if (lb) loop6++; else card6++; }
            }
            printf("unicast loop4=%lu loop6=%lu card4=%lu card6=%lu\n", loop4, loop6, card4, card6);
            FreeMibTable(u);
        }
        if (GetIpForwardTable2(AF_UNSPEC, &f) == NO_ERROR) {
            printf("forward sizeof row=%u table_to_row0=%u\n", (unsigned)sizeof(MIB_IPFORWARD_ROW2),
                   (unsigned)((char *)&f->Table[0] - (char *)f));
            FreeMibTable(f);
        }
    }
    return 0;
}
