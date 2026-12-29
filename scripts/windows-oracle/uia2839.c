/* UiaLookupId: the id of each GUID the SDK's UIAutomationCoreApi.h names,
 * for each AutomationIdentifierType (0 to 9), and what it answers for a
 * GUID it does not know, no GUID and a type there is none of (#2839); and
 * GetAnycastIpAddressTable: its row's layout, its errors and what it
 * lists on a machine with no anycast address (#2840).
 *
 * uia2839.inc is made by the workflow from the header: `G(Name_GUID)` per
 * name.
 *
 * cl /nologo /W3 /MT uia2839.c uiautomationcore.lib iphlpapi.lib ws2_32.lib ole32.lib
 */
#define INITGUID
#include <winsock2.h>
#include <ws2ipdef.h>
#include <iphlpapi.h>
#include <netioapi.h>
#include <ole2.h>
#include <uiautomation.h>
#include <stddef.h>
#include <stdio.h>

static int lookup(int type, const GUID *guid, int *fault)
{
    int id = 0;
    *fault = 0;
    __try {
        SetLastError(12345);
        id = UiaLookupId((enum AutomationIdentifierType)type, guid);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *fault = 1;
    }
    return id;
}

static void known(const char *name, const GUID *g)
{
    int type, fault, id, any = 0;
    printf("guid %08lx%04x%04x%02x%02x%02x%02x%02x%02x%02x%02x %s", g->Data1, g->Data2, g->Data3, g->Data4[0], g->Data4[1], g->Data4[2],
           g->Data4[3], g->Data4[4], g->Data4[5], g->Data4[6], g->Data4[7], name);
    for (type = 0; type < 10; type++) {
        id = lookup(type, g, &fault);
        if (id || fault) {
            printf(" %d=%d%s", type, id, fault ? "!" : "");
            any = 1;
        }
    }
    printf("%s\n", any ? "" : " none");
}

int main(void)
{
    static const GUID other = {0x12345678, 1, 2, {3, 4, 5, 6, 7, 8, 9, 10}};
    int type, fault, id;
    ULONG r, n;
    ADDRESS_FAMILY families[] = {AF_UNSPEC, AF_INET, AF_INET6, 99, 1};
    PMIB_ANYCASTIPADDRESS_TABLE table;
#define G(name) known(#name, &name);
#include "uia2839.inc"
#undef G
    for (type = -1; type < 11; type++) {
        id = lookup(type, &other, &fault);
        printf("unknown type=%d id=%d fault=%d error=%lu\n", type, id, fault, GetLastError());
        id = lookup(type, NULL, &fault);
        printf("null type=%d id=%d fault=%d\n", type, id, fault);
    }

    printf("anycast row=%u off_address=%u off_luid=%u off_index=%u off_scope=%u table_to_row0=%u\n", (unsigned)sizeof(MIB_ANYCASTIPADDRESS_ROW),
           (unsigned)offsetof(MIB_ANYCASTIPADDRESS_ROW, Address), (unsigned)offsetof(MIB_ANYCASTIPADDRESS_ROW, InterfaceLuid),
           (unsigned)offsetof(MIB_ANYCASTIPADDRESS_ROW, InterfaceIndex), (unsigned)offsetof(MIB_ANYCASTIPADDRESS_ROW, ScopeId),
           (unsigned)offsetof(MIB_ANYCASTIPADDRESS_TABLE, Table));
    for (n = 0; n < 5; n++) {
        table = (PMIB_ANYCASTIPADDRESS_TABLE)(ULONG_PTR)0x1234;
        r = GetAnycastIpAddressTable(families[n], &table);
        printf("anycast family%d ret=%lu changed=%d", families[n], r, table != (PMIB_ANYCASTIPADDRESS_TABLE)(ULONG_PTR)0x1234);
        if (r == 0) {
            printf(" null=%d", table == NULL);
            if (table) {
                printf(" count=%lu", table->NumEntries);
                FreeMibTable(table);
            }
        }
        printf("\n");
    }
    printf("anycast null ret=%lu\n", GetAnycastIpAddressTable(AF_UNSPEC, NULL));
    printf("anycast null99 ret=%lu\n", GetAnycastIpAddressTable(99, NULL));
    return 0;
}
