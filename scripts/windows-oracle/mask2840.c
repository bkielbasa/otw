/* ConvertLengthToIpv4Mask and ConvertIpv4MaskToLength (#2840).
 *
 * cl /nologo /W3 /MT mask2840.c iphlpapi.lib ws2_32.lib
 */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <iphlpapi.h>
#include <stdio.h>

static void to_mask(ULONG length)
{
    ULONG mask = 0xABABABAB, ret;
    unsigned char *b = (unsigned char *)&mask;
    SetLastError(12345);
    ret = ConvertLengthToIpv4Mask(length, &mask);
    printf("mask length=%lu ret=%lu bytes=%02x%02x%02x%02x error=%lu\n", length, ret, b[0], b[1], b[2], b[3], GetLastError());
}

static void to_length(unsigned a, unsigned b, unsigned c, unsigned d)
{
    ULONG mask, ret;
    UINT8 length = 0xAB;
    unsigned char bytes[4];
    bytes[0] = (unsigned char)a;
    bytes[1] = (unsigned char)b;
    bytes[2] = (unsigned char)c;
    bytes[3] = (unsigned char)d;
    memcpy(&mask, bytes, 4);
    SetLastError(12345);
    ret = ConvertIpv4MaskToLength(mask, &length);
    printf("length bytes=%02x%02x%02x%02x ret=%lu length=%u error=%lu\n", a, b, c, d, ret, length, GetLastError());
}

int main(void)
{
    ULONG i;
    for (i = 0; i <= 34; i++) to_mask(i);
    to_mask(255);
    to_mask(256);
    to_mask(0x80000000);
    to_mask(0xFFFFFFFF);
    __try {
        printf("mask null ret=%lu\n", ConvertLengthToIpv4Mask(24, NULL));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("mask null fault=%08lx\n", GetExceptionCode());
    }
    __try {
        printf("mask null bad length ret=%lu\n", ConvertLengthToIpv4Mask(33, NULL));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("mask null bad length fault=%08lx\n", GetExceptionCode());
    }
    to_length(0, 0, 0, 0);
    to_length(0x80, 0, 0, 0);
    to_length(0xFF, 0xFF, 0xFF, 0);
    to_length(0xFF, 0xFF, 0xF0, 0);
    to_length(0xFF, 0xFF, 0xFF, 0xFF);
    to_length(0xFF, 0, 0xFF, 0);
    to_length(0, 0, 0, 1);
    __try {
        printf("length null ret=%lu\n", ConvertIpv4MaskToLength(0xFFFFFF, NULL));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("length null fault=%08lx\n", GetExceptionCode());
    }
    return 0;
}
