/*
 * job2945.c: JobObjectGroupInformation (11) and JobObjectGroupInformationEx (14)
 * across QueryInformationJobObject, NtQueryInformationJobObject,
 * SetInformationJobObject and NtSetInformationJobObject, with an explicit job
 * handle and with NULL (from a process outside any job, in one job, and in
 * nested jobs), on x64 and x86 (#2945).
 *
 * Build:
 *   cl /nologo /W3 job2945.c /Febin/job2945-x64.exe
 *   cl /nologo /W3 job2945.c /Febin/job2945-x86.exe
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

typedef LONG (NTAPI *PFN_NtIsProcessInJob)(HANDLE, HANDLE);
typedef LONG (NTAPI *PFN_NtQueryInformationJobObject)(HANDLE, INT, PVOID, ULONG, PULONG);
typedef LONG (NTAPI *PFN_NtSetInformationJobObject)(HANDLE, INT, PVOID, ULONG);

static PFN_NtIsProcessInJob pNtIsProcessInJob;
static PFN_NtQueryInformationJobObject pNtQueryInformationJobObject;
static PFN_NtSetInformationJobObject pNtSetInformationJobObject;
static DWORD_PTR g_sys_mask;
static FILE *g_out;

#define SENTINEL_RET 0xDEADBEF0UL

static void load_ntdll(void)
{
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    pNtIsProcessInJob = (PFN_NtIsProcessInJob)GetProcAddress(ntdll, "NtIsProcessInJob");
    pNtQueryInformationJobObject =
        (PFN_NtQueryInformationJobObject)GetProcAddress(ntdll, "NtQueryInformationJobObject");
    pNtSetInformationJobObject =
        (PFN_NtSetInformationJobObject)GetProcAddress(ntdll, "NtSetInformationJobObject");
}

static void fmt_mask(char *dst, size_t cap, KAFFINITY mask)
{
    if (mask == 0) {
        snprintf(dst, cap, "ZERO");
    } else if (mask == (KAFFINITY)g_sys_mask) {
        snprintf(dst, cap, "SYS");
    } else if (mask == ~(KAFFINITY)0) {
        snprintf(dst, cap, "ALL");
    } else {
        snprintf(dst, cap, "0x%llX", (unsigned long long)mask);
    }
}

static void fmt_ret(char *dst, size_t cap, DWORD ret)
{
    if (ret == SENTINEL_RET) {
        snprintf(dst, cap, "unchanged");
    } else {
        snprintf(dst, cap, "%lu", (unsigned long)ret);
    }
}

/* Safe wrappers in case any user-mode wrapper dereferences a NULL buffer. */
static BOOL safe_k32_query(HANDLE job, int cls, void *buf, DWORD len, DWORD *ret, DWORD *gle, DWORD *exc)
{
    BOOL ok = FALSE;
    *exc = 0;
    SetLastError(0x11111111UL);
    __try {
        ok = QueryInformationJobObject(job, (JOBOBJECTINFOCLASS)cls, buf, len, ret);
        *gle = GetLastError();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *exc = GetExceptionCode();
        *gle = GetLastError();
    }
    return ok;
}

static LONG safe_nt_query(HANDLE job, int cls, void *buf, ULONG len, ULONG *ret, DWORD *exc)
{
    LONG st = 0;
    *exc = 0;
    __try {
        st = pNtQueryInformationJobObject(job, cls, buf, len, ret);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *exc = GetExceptionCode();
    }
    return st;
}

static BOOL safe_k32_set(HANDLE job, int cls, void *buf, DWORD len, DWORD *gle)
{
    BOOL ok = FALSE;
    SetLastError(0x11111111UL);
    __try {
        ok = SetInformationJobObject(job, (JOBOBJECTINFOCLASS)cls, buf, len);
        *gle = GetLastError();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *gle = GetExceptionCode();
    }
    return ok;
}

static LONG safe_nt_set(HANDLE job, int cls, void *buf, ULONG len)
{
    LONG st = 0;
    __try {
        st = pNtSetInformationJobObject(job, cls, buf, len);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        st = (LONG)GetExceptionCode();
    }
    return st;
}

/* Summarize what changed in `buf` (originally filled with 0xCC). */
static void fmt_buf_class11(char *dst, size_t cap, const unsigned char *buf, size_t total)
{
    size_t touched = 0;
    size_t i;
    for (i = 0; i < total; i++) {
        if (buf[i] != 0xCC) {
            touched = i + 1;
        }
    }
    if (touched == 0) {
        snprintf(dst, cap, "untouched");
        return;
    }
    if (touched == 2) {
        USHORT g = 0;
        memcpy(&g, buf, 2);
        snprintf(dst, cap, "touched=2 g0=%u", (unsigned)g);
    } else if (touched == 4) {
        USHORT g0 = 0, g1 = 0;
        memcpy(&g0, buf, 2);
        memcpy(&g1, buf + 2, 2);
        snprintf(dst, cap, "touched=4 g0=%u g1=%u", (unsigned)g0, (unsigned)g1);
    } else {
        snprintf(dst, cap, "touched=%lu b0=%02X b1=%02X",
                 (unsigned long)touched, (unsigned)buf[0], (unsigned)buf[1]);
    }
}

static void fmt_buf_class14(char *dst, size_t cap, const unsigned char *buf, size_t total)
{
    size_t touched = 0;
    size_t i;
    for (i = 0; i < total; i++) {
        if (buf[i] != 0xCC) {
            touched = i + 1;
        }
    }
    if (touched == 0) {
        snprintf(dst, cap, "untouched");
        return;
    }
    /* Check if bytes [sizeof(GROUP_AFFINITY)..total) are all 0xCC and [0..sizeof(GROUP_AFFINITY)) was written. */
    if (touched <= sizeof(GROUP_AFFINITY)) {
        GROUP_AFFINITY ga;
        char mstr[32];
        memset(&ga, 0, sizeof(ga));
        memcpy(&ga, buf, sizeof(ga));
        fmt_mask(mstr, sizeof(mstr), ga.Mask);
        snprintf(dst, cap, "1ga(mask=%s,grp=%u,res=%u/%u/%u)",
                 mstr,
                 (unsigned)ga.Group,
                 (unsigned)ga.Reserved[0],
                 (unsigned)ga.Reserved[1],
                 (unsigned)ga.Reserved[2]);
    } else {
        snprintf(dst, cap, "touched=%lu", (unsigned long)touched);
    }
}

static void probe_query_pair(const char *tag, HANDLE job, int cls, int pass_null_buf, DWORD len, int pass_ret)
{
    unsigned char buf[64];
    DWORD ret = SENTINEL_RET;
    DWORD gle = 0, exc = 0;
    BOOL ok;
    ULONG nt_ret = SENTINEL_RET;
    DWORD nt_exc = 0;
    LONG st;
    char r1[32], r2[32], b1[64], b2[64];

    memset(buf, 0xCC, sizeof(buf));
    ok = safe_k32_query(job, cls, pass_null_buf ? NULL : buf, len, pass_ret ? &ret : NULL, &gle, &exc);
    fmt_ret(r1, sizeof(r1), ret);
    if (cls == 11) {
        fmt_buf_class11(b1, sizeof(b1), buf, sizeof(buf));
    } else if (cls == 14) {
        fmt_buf_class14(b1, sizeof(b1), buf, sizeof(buf));
    } else {
        size_t i, touched = 0;
        for (i = 0; i < sizeof(buf); i++) {
            if (buf[i] != 0xCC) touched = i + 1;
        }
        snprintf(b1, sizeof(b1), touched ? "written" : "untouched");
    }

    memset(buf, 0xCC, sizeof(buf));
    st = safe_nt_query(job, cls, pass_null_buf ? NULL : buf, len, pass_ret ? &nt_ret : NULL, &nt_exc);
    fmt_ret(r2, sizeof(r2), nt_ret);
    if (cls == 11) {
        fmt_buf_class11(b2, sizeof(b2), buf, sizeof(buf));
    } else if (cls == 14) {
        fmt_buf_class14(b2, sizeof(b2), buf, sizeof(buf));
    } else {
        size_t i, touched = 0;
        for (i = 0; i < sizeof(buf); i++) {
            if (buf[i] != 0xCC) touched = i + 1;
        }
        snprintf(b2, sizeof(b2), touched ? "written" : "untouched");
    }

    fprintf(g_out,
            "%s cls=%d buf=%s len=%lu retp=%d | k32=%d err=%lu ret=%s %s | nt=0x%08lX ret=%s %s",
            tag,
            cls,
            pass_null_buf ? "NULL" : "ptr",
            (unsigned long)len,
            pass_ret,
            ok ? 1 : 0,
            ok ? 0UL : (unsigned long)gle,
            pass_ret ? r1 : "-",
            b1,
            (unsigned long)(ULONG)st,
            pass_ret ? r2 : "-",
            b2);
    if (exc || nt_exc) {
        fprintf(g_out, " exc=0x%lX/0x%lX", (unsigned long)exc, (unsigned long)nt_exc);
    }
    fprintf(g_out, "\n");
}

static void dump_job_state(const char *tag, HANDLE job)
{
    JOBOBJECT_BASIC_LIMIT_INFORMATION basic;
    USHORT grp[4];
    GROUP_AFFINITY ga[2];
    DWORD r_basic = 0, r_grp = 0, r_ga = 0;
    BOOL ok_b, ok_g, ok_x;
    char m_basic[32], m_ga[32];

    memset(&basic, 0, sizeof(basic));
    memset(grp, 0xCC, sizeof(grp));
    memset(ga, 0xCC, sizeof(ga));

    ok_b = QueryInformationJobObject(job, JobObjectBasicLimitInformation, &basic, sizeof(basic), &r_basic);
    ok_g = QueryInformationJobObject(job, (JOBOBJECTINFOCLASS)11, grp, sizeof(grp), &r_grp);
    ok_x = QueryInformationJobObject(job, (JOBOBJECTINFOCLASS)14, ga, sizeof(ga), &r_ga);

    fmt_mask(m_basic, sizeof(m_basic), basic.Affinity);
    fmt_mask(m_ga, sizeof(m_ga), ga[0].Mask);

    fprintf(g_out,
            "state %s | basic=%d(flags=0x%lX,aff=%s) | grp11=%d(ret=%lu,g0=%u) | ga14=%d(ret=%lu,mask=%s,grp=%u,res=%u/%u/%u)\n",
            tag,
            ok_b ? 1 : 0,
            (unsigned long)basic.LimitFlags,
            m_basic,
            ok_g ? 1 : 0,
            (unsigned long)r_grp,
            ok_g && r_grp >= 2 ? (unsigned)grp[0] : 999U,
            ok_x ? 1 : 0,
            (unsigned long)r_ga,
            ok_x && r_ga >= sizeof(GROUP_AFFINITY) ? m_ga : "?",
            ok_x && r_ga >= sizeof(GROUP_AFFINITY) ? (unsigned)ga[0].Group : 999U,
            ok_x && r_ga >= sizeof(GROUP_AFFINITY) ? (unsigned)ga[0].Reserved[0] : 999U,
            ok_x && r_ga >= sizeof(GROUP_AFFINITY) ? (unsigned)ga[0].Reserved[1] : 999U,
            ok_x && r_ga >= sizeof(GROUP_AFFINITY) ? (unsigned)ga[0].Reserved[2] : 999U);
}

static void run_explicit_job_tests(void)
{
    static const DWORD lens11[] = { 0, 1, 2, 3, 4, 8 };
    static const DWORD lens14[] = { 0, 1, 2, 4, 8, 11, 12, 15, 16, 17, 24, 32, 48 };
    HANDLE job;
    size_t i;

    /* 1. Invalid handle checks */
    probe_query_pair("bad_handle", (HANDLE)(ULONG_PTR)0xDEADBEEFUL, 11, 1, 0, 1);
    probe_query_pair("bad_handle", (HANDLE)(ULONG_PTR)0xDEADBEEFUL, 11, 0, 8, 1);
    probe_query_pair("bad_handle", (HANDLE)(ULONG_PTR)0xDEADBEEFUL, 14, 1, 0, 1);
    probe_query_pair("bad_handle", (HANDLE)(ULONG_PTR)0xDEADBEEFUL, 14, 0, 32, 1);
    probe_query_pair("bad_handle", (HANDLE)(ULONG_PTR)0xDEADBEEFUL, 0, 1, 0, 1);
    probe_query_pair("bad_handle", (HANDLE)(ULONG_PTR)0xDEADBEEFUL, 999, 1, 0, 1);

    /* 2. Fresh explicit job */
    job = CreateJobObjectW(NULL, NULL);
    dump_job_state("fresh", job);

    /* Reference: fixed-size class 2 and 4 with NULL/0 and short length */
    probe_query_pair("explicit_ref", job, 2, 1, 0, 1);
    probe_query_pair("explicit_ref", job, 2, 0, 4, 1);
    probe_query_pair("explicit_ref", job, 4, 1, 0, 1);
    probe_query_pair("explicit_ref", job, 4, 0, 2, 1);

    /* Class 11: NULL buffer and buffer lengths */
    probe_query_pair("explicit", job, 11, 1, 0, 1);
    probe_query_pair("explicit", job, 11, 1, 0, 0);
    probe_query_pair("explicit", job, 11, 1, 2, 1);
    probe_query_pair("explicit", job, 11, 1, 4, 1);
    for (i = 0; i < sizeof(lens11) / sizeof(lens11[0]); i++) {
        probe_query_pair("explicit", job, 11, 0, lens11[i], 1);
        probe_query_pair("explicit", job, 11, 0, lens11[i], 0);
    }

    /* Class 14: NULL buffer and buffer lengths */
    probe_query_pair("explicit", job, 14, 1, 0, 1);
    probe_query_pair("explicit", job, 14, 1, 0, 0);
    probe_query_pair("explicit", job, 14, 1, (DWORD)sizeof(GROUP_AFFINITY), 1);
    for (i = 0; i < sizeof(lens14) / sizeof(lens14[0]); i++) {
        probe_query_pair("explicit", job, 14, 0, lens14[i], 1);
        probe_query_pair("explicit", job, 14, 0, lens14[i], 0);
    }

    CloseHandle(job);

    /* 3. SetInformationJobObject / NtSetInformationJobObject interactions */
    {
        /* 3a: BasicLimit with JOB_OBJECT_LIMIT_AFFINITY = 1 */
        HANDLE jobA = CreateJobObjectW(NULL, NULL);
        JOBOBJECT_BASIC_LIMIT_INFORMATION basic;
        DWORD gle = 0;
        BOOL ok;
        memset(&basic, 0, sizeof(basic));
        basic.LimitFlags = JOB_OBJECT_LIMIT_AFFINITY;
        basic.Affinity = 1;
        ok = safe_k32_set(jobA, 2, &basic, sizeof(basic), &gle);
        fprintf(g_out, "set_basic_aff1 k32=%d err=%lu\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle);
        dump_job_state("after_basic_aff1", jobA);
        CloseHandle(jobA);
    }

    {
        /* 3b: Set class 11 (JobObjectGroupInformation) */
        HANDLE jobB = CreateJobObjectW(NULL, NULL);
        USHORT gbuf[2];
        DWORD gle = 0;
        BOOL ok;
        LONG st;

        gbuf[0] = 0;
        gbuf[1] = 0;
        ok = safe_k32_set(jobB, 11, NULL, 0, &gle);
        st = safe_nt_set(jobB, 11, NULL, 0);
        fprintf(g_out, "set11 len=0 NULL | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        ok = safe_k32_set(jobB, 11, gbuf, 1, &gle);
        st = safe_nt_set(jobB, 11, gbuf, 1);
        fprintf(g_out, "set11 len=1 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        ok = safe_k32_set(jobB, 11, gbuf, 3, &gle);
        st = safe_nt_set(jobB, 11, gbuf, 3);
        fprintf(g_out, "set11 len=3 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        gbuf[0] = 99;
        ok = safe_k32_set(jobB, 11, gbuf, 2, &gle);
        st = safe_nt_set(jobB, 11, gbuf, 2);
        fprintf(g_out, "set11 grp=99 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        gbuf[0] = 0;
        gbuf[1] = 0;
        ok = safe_k32_set(jobB, 11, gbuf, 4, &gle);
        st = safe_nt_set(jobB, 11, gbuf, 4);
        fprintf(g_out, "set11 dup00 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        gbuf[0] = 0;
        ok = safe_k32_set(jobB, 11, gbuf, 2, &gle);
        fprintf(g_out, "set11 grp=0 | k32=%d err=%lu\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle);
        dump_job_state("after_set11_grp0", jobB);
        CloseHandle(jobB);
    }

    {
        /* 3c: Set class 14 (JobObjectGroupInformationEx) */
        HANDLE jobC = CreateJobObjectW(NULL, NULL);
        GROUP_AFFINITY gas[2];
        DWORD gle = 0;
        BOOL ok;
        LONG st;
        DWORD sz = (DWORD)sizeof(GROUP_AFFINITY);

        memset(gas, 0, sizeof(gas));
        ok = safe_k32_set(jobC, 14, NULL, 0, &gle);
        st = safe_nt_set(jobC, 14, NULL, 0);
        fprintf(g_out, "set14 len=0 NULL | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        ok = safe_k32_set(jobC, 14, gas, sz - 1, &gle);
        st = safe_nt_set(jobC, 14, gas, sz - 1);
        fprintf(g_out, "set14 len=sz-1 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        ok = safe_k32_set(jobC, 14, gas, sz + 1, &gle);
        st = safe_nt_set(jobC, 14, gas, sz + 1);
        fprintf(g_out, "set14 len=sz+1 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        /* Mask = 0 */
        memset(gas, 0, sizeof(gas));
        ok = safe_k32_set(jobC, 14, gas, sz, &gle);
        st = safe_nt_set(jobC, 14, gas, sz);
        fprintf(g_out, "set14 mask=0 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        /* Invalid group = 99 */
        memset(gas, 0, sizeof(gas));
        gas[0].Mask = 1;
        gas[0].Group = 99;
        ok = safe_k32_set(jobC, 14, gas, sz, &gle);
        st = safe_nt_set(jobC, 14, gas, sz);
        fprintf(g_out, "set14 grp=99 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        /* Non-zero Reserved[0] */
        memset(gas, 0, sizeof(gas));
        gas[0].Mask = 1;
        gas[0].Group = 0;
        gas[0].Reserved[0] = 1;
        ok = safe_k32_set(jobC, 14, gas, sz, &gle);
        st = safe_nt_set(jobC, 14, gas, sz);
        fprintf(g_out, "set14 res0=1 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        /* Mask outside sys_mask (if sys_mask != ALL) */
        if ((KAFFINITY)g_sys_mask != ~(KAFFINITY)0) {
            memset(gas, 0, sizeof(gas));
            gas[0].Mask = ~(KAFFINITY)0;
            gas[0].Group = 0;
            ok = safe_k32_set(jobC, 14, gas, sz, &gle);
            st = safe_nt_set(jobC, 14, gas, sz);
            fprintf(g_out, "set14 mask=ALL | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);
        }

        /* Duplicate group 0 in 2 entries */
        memset(gas, 0, sizeof(gas));
        gas[0].Mask = 1;
        gas[0].Group = 0;
        gas[1].Mask = 1;
        gas[1].Group = 0;
        ok = safe_k32_set(jobC, 14, gas, 2 * sz, &gle);
        st = safe_nt_set(jobC, 14, gas, 2 * sz);
        fprintf(g_out, "set14 dup00 | k32=%d err=%lu | nt=0x%08lX\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        /* Valid: Mask = 1, Group = 0 */
        memset(gas, 0, sizeof(gas));
        gas[0].Mask = 1;
        gas[0].Group = 0;
        ok = safe_k32_set(jobC, 14, gas, sz, &gle);
        fprintf(g_out, "set14 mask=1,grp=0 | k32=%d err=%lu\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle);
        dump_job_state("after_set14_mask1", jobC);

        /* What if BasicLimit is set WITHOUT JOB_OBJECT_LIMIT_AFFINITY afterwards? Does Mask=1 stay or reset? */
        {
            JOBOBJECT_BASIC_LIMIT_INFORMATION b2;
            memset(&b2, 0, sizeof(b2));
            b2.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            b2.ActiveProcessLimit = 5;
            ok = safe_k32_set(jobC, 2, &b2, sizeof(b2), &gle);
            fprintf(g_out, "set_basic_noaff_after_set14 | k32=%d err=%lu\n", ok ? 1 : 0, ok ? 0UL : (unsigned long)gle);
            dump_job_state("after_basic_noaff", jobC);
        }
        CloseHandle(jobC);
    }
}

static void run_null_handle_tests(void)
{
    BOOL in_job = TRUE;
    LONG nt_in = pNtIsProcessInJob(GetCurrentProcess(), NULL);
    BOOL ok_ij = IsProcessInJob(GetCurrentProcess(), NULL, &in_job);
    DWORD sz = (DWORD)sizeof(GROUP_AFFINITY);
    GROUP_AFFINITY ga_one;
    DWORD gle = 0;
    BOOL ok;
    LONG st;

    memset(&ga_one, 0, sizeof(ga_one));
    ga_one.Mask = 1;
    ga_one.Group = 0;

    fprintf(g_out, "null_phase start ok=%d in_job=%d nt=0x%08lX\n",
            ok_ij ? 1 : 0, in_job ? 1 : 0, (unsigned long)(ULONG)nt_in);

    /* Phase A: Not in any job (in_job == 0) */
    probe_query_pair("nojob_null", NULL, 2, 1, 0, 1);
    probe_query_pair("nojob_null", NULL, 2, 0, (DWORD)sizeof(JOBOBJECT_BASIC_LIMIT_INFORMATION), 1);
    probe_query_pair("nojob_null", NULL, 4, 0, 4, 1);
    probe_query_pair("nojob_null", NULL, 11, 1, 0, 1);
    probe_query_pair("nojob_null", NULL, 11, 1, 0, 0);
    probe_query_pair("nojob_null", NULL, 11, 0, 1, 1);
    probe_query_pair("nojob_null", NULL, 11, 0, 2, 1);
    probe_query_pair("nojob_null", NULL, 11, 0, 8, 1);
    probe_query_pair("nojob_null", NULL, 14, 1, 0, 1);
    probe_query_pair("nojob_null", NULL, 14, 1, 0, 0);
    probe_query_pair("nojob_null", NULL, 14, 0, 4, 1);
    probe_query_pair("nojob_null", NULL, 14, 0, sz, 1);
    probe_query_pair("nojob_null", NULL, 14, 0, 48, 1);
    probe_query_pair("nojob_null", NULL, 0, 1, 0, 1);
    probe_query_pair("nojob_null", NULL, 999, 1, 0, 1);
    probe_query_pair("nojob_null", NULL, 999, 0, 48, 1);

    ok = safe_k32_set(NULL, 14, &ga_one, sz, &gle);
    st = safe_nt_set(NULL, 14, &ga_one, sz);
    fprintf(g_out, "nojob_set_null14 | k32=%d err=%lu | nt=0x%08lX\n",
            ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

    /* Phase B: Join outerJob (default limits) and query with NULL */
    {
        HANDLE outer = CreateJobObjectW(NULL, NULL);
        BOOL assigned = AssignProcessToJobObject(outer, GetCurrentProcess());
        in_job = FALSE;
        IsProcessInJob(GetCurrentProcess(), NULL, &in_job);
        nt_in = pNtIsProcessInJob(GetCurrentProcess(), NULL);
        fprintf(g_out, "injob1 assigned=%d in_job=%d nt=0x%08lX\n",
                assigned ? 1 : 0, in_job ? 1 : 0, (unsigned long)(ULONG)nt_in);

        probe_query_pair("injob_null", NULL, 11, 1, 0, 1);
        probe_query_pair("injob_null", NULL, 11, 1, 0, 0);
        probe_query_pair("injob_null", NULL, 11, 0, 1, 1);
        probe_query_pair("injob_null", NULL, 11, 0, 2, 1);
        probe_query_pair("injob_null", NULL, 11, 0, 8, 1);

        probe_query_pair("injob_null", NULL, 14, 1, 0, 1);
        probe_query_pair("injob_null", NULL, 14, 1, 0, 0);
        probe_query_pair("injob_null", NULL, 14, 0, 4, 1);
        probe_query_pair("injob_null", NULL, 14, 0, sz - 1, 1);
        probe_query_pair("injob_null", NULL, 14, 0, sz, 1);
        probe_query_pair("injob_null", NULL, 14, 0, sz, 0);
        probe_query_pair("injob_null", NULL, 14, 0, 48, 1);
        probe_query_pair("injob_null", NULL, 0, 1, 0, 1);
        probe_query_pair("injob_null", NULL, 999, 1, 0, 1);

        /* Does SetInformationJobObject accept NULL when IN a job? */
        ok = safe_k32_set(NULL, 14, &ga_one, sz, &gle);
        st = safe_nt_set(NULL, 14, &ga_one, sz);
        fprintf(g_out, "injob_set_null14 | k32=%d err=%lu | nt=0x%08lX\n",
                ok ? 1 : 0, ok ? 0UL : (unsigned long)gle, (unsigned long)(ULONG)st);

        /* Set outer job UI = 0x10 and GroupInformationEx Mask = SYS, then join inner job with UI = 0x20 and Mask = 1 */
        {
            DWORD ui_outer = 0x10, ui_inner = 0x20, ui_got = 0, r_ui = 0;
            HANDLE inner = CreateJobObjectW(NULL, NULL);
            SetInformationJobObject(outer, JobObjectBasicUIRestrictions, &ui_outer, 4);
            SetInformationJobObject(inner, JobObjectBasicUIRestrictions, &ui_inner, 4);
            SetInformationJobObject(inner, (JOBOBJECTINFOCLASS)14, &ga_one, sz);
            assigned = AssignProcessToJobObject(inner, GetCurrentProcess());
            QueryInformationJobObject(NULL, JobObjectBasicUIRestrictions, &ui_got, 4, &r_ui);
            fprintf(g_out, "nested assigned=%d null_ui=0x%lX\n", assigned ? 1 : 0, (unsigned long)ui_got);
            dump_job_state("nested_null", NULL);
            dump_job_state("nested_outer", outer);
            dump_job_state("nested_inner", inner);
            CloseHandle(inner);
        }
        CloseHandle(outer);
    }
}

int main(int argc, char **argv)
{
    DWORD_PTR proc_mask = 0, sys_mask = 0;
    BOOL in_job = FALSE;

    load_ntdll();
    GetProcessAffinityMask(GetCurrentProcess(), &proc_mask, &sys_mask);
    g_sys_mask = sys_mask;

    if (argc >= 3 && strcmp(argv[1], "nojob") == 0) {
        FILE *f = NULL;
        if (fopen_s(&f, argv[2], "wb") != 0 || !f) {
            return 2;
        }
        g_out = f;
        run_null_handle_tests();
        fclose(f);
        return 0;
    }

    g_out = stdout;
    IsProcessInJob(GetCurrentProcess(), NULL, &in_job);
    fprintf(g_out,
            "# ptr=%lu sizeof_ga=%lu off_grp=%lu off_res=%lu groups=%u active0=%lu proc_mask=0x%llX sys_mask=0x%llX step_in_job=%d\n",
            (unsigned long)sizeof(void *),
            (unsigned long)sizeof(GROUP_AFFINITY),
            (unsigned long)offsetof(GROUP_AFFINITY, Group),
            (unsigned long)offsetof(GROUP_AFFINITY, Reserved),
            (unsigned)GetActiveProcessorGroupCount(),
            (unsigned long)GetActiveProcessorCount(0),
            (unsigned long long)proc_mask,
            (unsigned long long)sys_mask,
            in_job ? 1 : 0);

    run_explicit_job_tests();

    /* Try CREATE_BREAKAWAY_FROM_JOB first if we are given an output path for nojob. */
    if (argc >= 3 && strcmp(argv[1], "try_breakaway") == 0) {
        char exe[MAX_PATH];
        char cmd[1024];
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        GetModuleFileNameA(NULL, exe, MAX_PATH);
        snprintf(cmd, sizeof(cmd), "\"%s\" nojob \"%s\"", exe, argv[2]);
        memset(&si, 0, sizeof(si));
        si.cb = sizeof(si);
        memset(&pi, 0, sizeof(pi));
        if (CreateProcessA(exe, cmd, NULL, NULL, FALSE, CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW, NULL, NULL, &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 15000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            fprintf(g_out, "# breakaway=ok\n");
        } else {
            fprintf(g_out, "# breakaway=err_%lu\n", (unsigned long)GetLastError());
        }
    }

    fflush(g_out);
    return 0;
}
