/* A card's own DNS-over-HTTPS setting for a server, set as Windows 11's
 * Settings sets it (#526): SetInterfaceDnsSettings with
 * DNS_INTERFACE_SETTINGS3's server properties (netioapi.h). Usage:
 *   doh526.exe {interface-guid} server flags [template]
 * flags: DNS_DOH_SERVER_SETTINGS' Flags; -1 sets the server with no DoH
 * property. Prints the result and what GetInterfaceDnsSettings reads
 * back. Build: cl /nologo /W3 doh526.c iphlpapi.lib ole32.lib */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <netioapi.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

int wmain(int argc, wchar_t **argv) {
    GUID guid;
    if (argc < 4 || CLSIDFromString(argv[1], &guid) != S_OK) {
        printf("usage: doh526 {guid} server flags [template]\n");
        return 2;
    }
#ifdef DNS_INTERFACE_SETTINGS_VERSION3
    {
        DNS_INTERFACE_SETTINGS3 s;
        DNS_DOH_SERVER_SETTINGS doh;
        DNS_SERVER_PROPERTY property;
        DNS_INTERFACE_SETTINGS3 back;
        DWORD r;
        long long flags = _wtoi64(argv[3]);
        ZeroMemory(&s, sizeof s);
        ZeroMemory(&property, sizeof property);
        s.Version = DNS_INTERFACE_SETTINGS_VERSION3;
        s.Flags = DNS_SETTING_NAMESERVER;
        s.NameServer = argv[2];
        if (flags >= 0) {
            doh.Template = argc > 4 ? argv[4] : NULL;
            doh.Flags = (ULONG64)flags;
            property.Version = DNS_SERVER_PROPERTY_VERSION1;
            property.ServerIndex = 0;
            property.Type = DnsServerDohProperty;
            property.Property.DohSettings = &doh;
            s.Flags |= DNS_SETTING_DOH;
            s.cServerProperties = 1;
            s.ServerProperties = &property;
        } else {
            s.Flags |= DNS_SETTING_DOH;
        }
        r = SetInterfaceDnsSettings(guid, (DNS_INTERFACE_SETTINGS *)&s);
        printf("SetInterfaceDnsSettings server %ls flags %lld template %ls -> %lu\n", argv[2], flags, argc > 4 ? argv[4] : L"(none)", r);
        ZeroMemory(&back, sizeof back);
        back.Version = DNS_INTERFACE_SETTINGS_VERSION3;
        r = GetInterfaceDnsSettings(guid, (DNS_INTERFACE_SETTINGS *)&back);
        printf("GetInterfaceDnsSettings -> %lu flags 0x%llx nameserver %ls properties %lu\n", r, (unsigned long long)back.Flags, back.NameServer ? back.NameServer : L"", back.cServerProperties);
        for (ULONG i = 0; r == 0 && i < back.cServerProperties; i++) {
            DNS_SERVER_PROPERTY *p = &back.ServerProperties[i];
            if (p->Type == DnsServerDohProperty && p->Property.DohSettings)
                printf("  property %lu: server %lu doh flags 0x%llx template %ls\n", i, p->ServerIndex, (unsigned long long)p->Property.DohSettings->Flags,
                       p->Property.DohSettings->Template ? p->Property.DohSettings->Template : L"(null)");
            else
                printf("  property %lu: server %lu type %d\n", i, p->ServerIndex, (int)p->Type);
        }
        if (r == 0)
            FreeInterfaceDnsSettings((DNS_INTERFACE_SETTINGS *)&back);
    }
    return 0;
#else
    printf("this SDK has no DNS_INTERFACE_SETTINGS_VERSION3\n");
    return 3;
#endif
}
