/* What IEnumNetworks::Next and IEnumNetworkConnections::Next leave in the
 * caller's slots and count once there is nothing more (#1851's chain: Qt's
 * network information backend calls Next(1, &network, NULL) until the
 * slot it gets back is NULL, so an enumerator that leaves the slot as it
 * was never ends).
 *
 * Each line: a case, then hr=, fetched= (cd: left as it was) and what each
 * slot holds afterwards (null, kept: the value put there before, obj: an
 * interface pointer). The number of networks the runner has is printed
 * apart (items=), as it is the machine's.
 *
 * cl /nologo /W3 /MT nlm1851.c
 */
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <objbase.h>
#include <netlistmgr.h>
#include <stdio.h>

#pragma comment(lib, "ole32.lib")

#define KEPT ((void *)0x1234)
#define UNSET 0xcdcdcdcdu

static const char *slot(void *p)
{
    return p == NULL ? "null" : p == KEPT ? "kept" : "obj";
}

/* Next(1, &slot, fetched?) until it is not S_OK, then once more. */
static void networks(INetworkListManager *nlm, const char *label, NLM_ENUM_NETWORK flags, int with_count)
{
    IEnumNetworks *list = NULL;
    HRESULT hr = INetworkListManager_GetNetworks(nlm, flags, &list);
    printf("nlm-%s-get hr=0x%08lx\n", label, (unsigned long)hr);
    if (FAILED(hr) || !list)
        return;
    int items = 0;
    for (int round = 0; round < 64; round++) {
        INetwork *item = KEPT;
        ULONG fetched = UNSET;
        hr = IEnumNetworks_Next(list, 1, &item, with_count ? &fetched : NULL);
        if (hr == S_OK && item && item != KEPT) {
            items++;
            INetwork_Release(item);
            continue;
        }
        if (with_count && fetched == UNSET)
            printf("nlm-%s-end hr=0x%08lx fetched=cd slot=%s\n", label, (unsigned long)hr, slot(item));
        else if (with_count)
            printf("nlm-%s-end hr=0x%08lx fetched=%lu slot=%s\n", label, (unsigned long)hr, fetched, slot(item));
        else
            printf("nlm-%s-end hr=0x%08lx slot=%s\n", label, (unsigned long)hr, slot(item));
        item = KEPT;
        fetched = UNSET;
        hr = IEnumNetworks_Next(list, 1, &item, with_count ? &fetched : NULL);
        printf("nlm-%s-again hr=0x%08lx slot=%s\n", label, (unsigned long)hr, slot(item));
        break;
    }
    printf("items %s=%d\n", label, items);
    /* Two asked for after a Reset: what the second slot holds. */
    IEnumNetworks_Reset(list);
    INetwork *two[2] = {KEPT, KEPT};
    ULONG fetched = UNSET;
    hr = IEnumNetworks_Next(list, 2, two, &fetched);
    if (hr == S_OK) {
        printf("nlm-%s-two hr=0x%08lx (two networks)\n", label, (unsigned long)hr);
    } else {
        printf("nlm-%s-two hr=0x%08lx second=%s\n", label, (unsigned long)hr, slot(two[1]));
    }
    for (int i = 0; i < 2; i++)
        if (two[i] && two[i] != KEPT)
            INetwork_Release(two[i]);
    IEnumNetworks_Release(list);
}

static void connections(INetworkListManager *nlm)
{
    IEnumNetworkConnections *list = NULL;
    HRESULT hr = INetworkListManager_GetNetworkConnections(nlm, &list);
    printf("nlm-conn-get hr=0x%08lx\n", (unsigned long)hr);
    if (FAILED(hr) || !list)
        return;
    int items = 0;
    for (int round = 0; round < 64; round++) {
        INetworkConnection *item = KEPT;
        hr = IEnumNetworkConnections_Next(list, 1, &item, NULL);
        if (hr == S_OK && item && item != KEPT) {
            items++;
            INetworkConnection_Release(item);
            continue;
        }
        printf("nlm-conn-end hr=0x%08lx slot=%s\n", (unsigned long)hr, slot(item));
        break;
    }
    printf("items conn=%d\n", items);
    IEnumNetworkConnections_Release(list);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    HRESULT hr = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    printf("nlm-init hr=0x%08lx\n", (unsigned long)hr);
    INetworkListManager *nlm = NULL;
    hr = CoCreateInstance(&CLSID_NetworkListManager, NULL, CLSCTX_ALL, &IID_INetworkListManager, (void **)&nlm);
    printf("nlm-create hr=0x%08lx\n", (unsigned long)hr);
    if (FAILED(hr))
        return 1;
    networks(nlm, "all", NLM_ENUM_NETWORK_ALL, 1);
    networks(nlm, "all-nocount", NLM_ENUM_NETWORK_ALL, 0);
    networks(nlm, "connected", NLM_ENUM_NETWORK_CONNECTED, 0);
    connections(nlm);
    INetworkListManager_Release(nlm);
    printf("end\n");
    return 0;
}
