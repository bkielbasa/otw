/* The SIDs SDDL's two-letter aliases name (#1913): CPython's
 * os.mkdir(path, 0o700) converts "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)
 * (A;OICI;FA;;;OW)" and OTW did not know OW.
 *
 * Built: cl /nologo /W3 sddl1913.c advapi32.lib
 * Prints lines of
 *   ALIAS -> S-1-...            (ConvertStringSidToSidW)
 *   ALIAS -> err=E
 *   sddl TEXT -> ok|err=E       (ConvertStringSecurityDescriptorTo...)
 * Aliases whose SID is the machine's or a domain's (S-1-5-21-...) are
 * printed as S-1-5-21-* so the file does not name the runner.
 */
#include <windows.h>
#include <sddl.h>
#include <stdio.h>
#include <string.h>

int main(void)
{
    char a, b;
    for (a = 'A'; a <= 'Z'; a++) {
        for (b = 'A'; b <= 'Z'; b++) {
            WCHAR alias[3] = { (WCHAR)a, (WCHAR)b, 0 };
            PSID sid = NULL;
            if (ConvertStringSidToSidW(alias, &sid)) {
                LPWSTR text = NULL;
                ConvertSidToStringSidW(sid, &text);
                if (wcsncmp(text, L"S-1-5-21-", 9) == 0)
                    printf("%c%c -> S-1-5-21-*\n", a, b);
                else
                    printf("%c%c -> %ls\n", a, b, text);
                LocalFree(text);
                LocalFree(sid);
            }
        }
    }
    {
        static const WCHAR *texts[] = {
            L"D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)",
            L"D:(A;;FA;;;QQ)",
            L"D:(A;;FA;;;S-1-3-4)",
        };
        int i;
        for (i = 0; i < 3; i++) {
            PSECURITY_DESCRIPTOR sd = NULL;
            ULONG size = 0;
            if (ConvertStringSecurityDescriptorToSecurityDescriptorW(texts[i], SDDL_REVISION_1, &sd, &size)) {
                printf("sddl %ls -> ok size=%lu\n", texts[i], size);
                LocalFree(sd);
            } else {
                printf("sddl %ls -> err=%lu\n", texts[i], GetLastError());
            }
        }
    }
    return 0;
}
