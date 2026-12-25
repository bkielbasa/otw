/* crt2145i.exe: imports crt2145d.dll; exits 0 when the loader found it
 * (crt2145.c, #2145). */
__declspec(dllimport) int crt2145_answer(void);

int main(void)
{
    return crt2145_answer();
}
