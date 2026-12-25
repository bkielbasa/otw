/* What CreateFile does with a volume or a disk's device path (#1990: Total
 * Commander 11.58 opens "\\.\c:" with READ_CONTROL and OPEN_ALWAYS as it
 * reads its drive list, and "\\.\A:" with access 0): for an elevated
 * caller (the runner's own token) and an unprivileged one (the same token
 * restricted: Administrators deny-only, no privileges, impersonated),
 * which opens succeed with which last error; then what GetFileType,
 * GetFileInformationByHandle, GetFileSize, GetVolumeInformationByHandleW,
 * the common DeviceIoControl queries and ReadFile do with the handle.
 * Nothing is ever written to a volume or disk.
 *
 *   cl /nologo /W3 vol1990.c advapi32.lib
 *   vol1990.exe > vol1990.txt
 *
 * No serial number, label or size of the runner's disk is printed:
 * sizes as "nonzero", serials not at all. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <winioctl.h>
#include <stdio.h>
#include <string.h>

static const WCHAR *paths[] = {
    L"\\\\.\\C:", L"\\\\.\\c:", L"\\\\?\\C:", L"\\\\.\\C:\\", L"\\\\.\\Q:", L"\\\\.\\A:",
    L"\\\\.\\PhysicalDrive0", L"\\\\.\\physicaldrive0", L"\\\\.\\PhysicalDrive9", L"\\\\.\\C",
};
static const DWORD accesses[] = {0, READ_CONTROL, FILE_READ_ATTRIBUTES, GENERIC_READ, GENERIC_READ | GENERIC_WRITE};

static HANDLE open(const WCHAR *path, DWORD access, DWORD share, DWORD disposition, DWORD flags, DWORD *err) {
    SetLastError(0xDEAD);
    HANDLE h = CreateFileW(path, access, share, NULL, disposition, flags, NULL);
    *err = GetLastError();
    return h;
}

static void opens(void) {
    for (int p = 0; p < sizeof paths / sizeof *paths; p++) {
        for (int a = 0; a < sizeof accesses / sizeof *accesses; a++) {
            for (DWORD d = 1; d <= 5; d++) {
                DWORD err;
                HANDLE h = open(paths[p], accesses[a], FILE_SHARE_READ | FILE_SHARE_WRITE, d, 0, &err);
                printf(" open %ls access %08lx share 3 disposition %lu -> %s err %lu\n", paths[p], accesses[a], d, h == INVALID_HANDLE_VALUE ? "fail" : "handle", err);
                if (h != INVALID_HANDLE_VALUE)
                    CloseHandle(h);
            }
        }
    }
    /* Share 0, and FILE_FLAG_BACKUP_SEMANTICS, of the volume. */
    for (int a = 0; a < 4; a++) {
        DWORD err;
        HANDLE h = open(L"\\\\.\\C:", accesses[a], 0, OPEN_EXISTING, 0, &err);
        printf(" open \\\\.\\C: access %08lx share 0 disposition 3 -> %s err %lu\n", accesses[a], h == INVALID_HANDLE_VALUE ? "fail" : "handle", err);
        if (h != INVALID_HANDLE_VALUE)
            CloseHandle(h);
        h = open(L"\\\\.\\C:", accesses[a], 3, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, &err);
        printf(" open \\\\.\\C: access %08lx share 3 disposition 3 backup -> %s err %lu\n", accesses[a], h == INVALID_HANDLE_VALUE ? "fail" : "handle", err);
        if (h != INVALID_HANDLE_VALUE)
            CloseHandle(h);
    }
}

static void ioctl(HANDLE h, const char *name, DWORD code, const void *in, DWORD in_size, DWORD out_size) {
    static BYTE out[4096];
    DWORD got = 0xCDCDCDCD;
    memset(out, 0xCC, sizeof out);
    SetLastError(0xDEAD);
    BOOL ok = DeviceIoControl(h, code, (void *)in, in_size, out_size ? out : NULL, out_size, &got, NULL);
    DWORD err = GetLastError();
    printf("  ioctl %s out %lu -> %d err %lu got %s", name, out_size, ok, ok ? 0 : err, got == 0xCDCDCDCD ? "untouched" : "");
    if (got != 0xCDCDCDCD)
        printf("%lu", got);
    if (ok) {
        switch (code) {
        case IOCTL_STORAGE_GET_DEVICE_NUMBER: {
            STORAGE_DEVICE_NUMBER *n = (STORAGE_DEVICE_NUMBER *)out;
            printf(" type %lu number %lu partition %lu", n->DeviceType, n->DeviceNumber, n->PartitionNumber);
            break;
        }
        case IOCTL_DISK_GET_DRIVE_GEOMETRY: {
            DISK_GEOMETRY *g = (DISK_GEOMETRY *)out;
            printf(" media %d cylinders %s tracks/cyl %lu sectors/track %lu bytes/sector %lu", g->MediaType, g->Cylinders.QuadPart ? "nonzero" : "0", g->TracksPerCylinder, g->SectorsPerTrack, g->BytesPerSector);
            break;
        }
        case IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: {
            DISK_GEOMETRY_EX *g = (DISK_GEOMETRY_EX *)out;
            printf(" media %d tracks/cyl %lu sectors/track %lu bytes/sector %lu size %s", g->Geometry.MediaType, g->Geometry.TracksPerCylinder, g->Geometry.SectorsPerTrack, g->Geometry.BytesPerSector, g->DiskSize.QuadPart ? "nonzero" : "0");
            break;
        }
        case IOCTL_DISK_GET_LENGTH_INFO:
            printf(" length %s", ((GET_LENGTH_INFORMATION *)out)->Length.QuadPart ? "nonzero" : "0");
            break;
        case FSCTL_GET_NTFS_VOLUME_DATA: {
            NTFS_VOLUME_DATA_BUFFER *v = (NTFS_VOLUME_DATA_BUFFER *)out;
            printf(" bytes/sector %lu bytes/cluster %lu bytes/record %lu clusters/record %lu", v->BytesPerSector, v->BytesPerCluster, v->BytesPerFileRecordSegment, v->ClustersPerFileRecordSegment);
            if (got >= sizeof *v + sizeof(NTFS_EXTENDED_VOLUME_DATA)) {
                NTFS_EXTENDED_VOLUME_DATA *e = (NTFS_EXTENDED_VOLUME_DATA *)(v + 1);
                printf(" extended size %lu version %u.%u", e->ByteCount, e->MajorVersion, e->MinorVersion);
            }
            break;
        }
        case IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: {
            VOLUME_DISK_EXTENTS *x = (VOLUME_DISK_EXTENTS *)out;
            printf(" extents %lu disk %lu", x->NumberOfDiskExtents, x->Extents[0].DiskNumber);
            break;
        }
        case IOCTL_DISK_GET_PARTITION_INFO_EX: {
            PARTITION_INFORMATION_EX *x = (PARTITION_INFORMATION_EX *)out;
            printf(" style %d number %lu length %s", x->PartitionStyle, x->PartitionNumber, x->PartitionLength.QuadPart ? "nonzero" : "0");
            break;
        }
        case IOCTL_STORAGE_QUERY_PROPERTY: {
            STORAGE_DEVICE_DESCRIPTOR *x = (STORAGE_DEVICE_DESCRIPTOR *)out;
            printf(" version %lu size %lu type %u removable %u bus %d", x->Version, x->Size, x->DeviceType, x->RemovableMedia, x->BusType);
            break;
        }
        case IOCTL_STORAGE_GET_HOTPLUG_INFO: {
            STORAGE_HOTPLUG_INFO *x = (STORAGE_HOTPLUG_INFO *)out;
            printf(" size %lu media-removable %u media-hotplug %u device-hotplug %u", x->Size, x->MediaRemovable, x->MediaHotplug, x->DeviceHotplug);
            break;
        }
        }
    }
    printf("\n");
}

static void queries(const WCHAR *path, DWORD access) {
    DWORD err;
    HANDLE h = open(path, access, FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_EXISTING, 0, &err);
    printf(" handle %ls access %08lx -> %s err %lu\n", path, access, h == INVALID_HANDLE_VALUE ? "fail" : "handle", err);
    if (h == INVALID_HANDLE_VALUE)
        return;
    SetLastError(0xDEAD);
    DWORD type = GetFileType(h);
    printf("  GetFileType %lu err %lu\n", type, GetLastError());
    BY_HANDLE_FILE_INFORMATION bh;
    memset(&bh, 0xCC, sizeof bh);
    SetLastError(0xDEAD);
    BOOL ok = GetFileInformationByHandle(h, &bh);
    printf("  GetFileInformationByHandle %d err %lu", ok, ok ? 0 : GetLastError());
    if (ok)
        printf(" attributes %08lx size %s links %lu index %s", bh.dwFileAttributes, bh.nFileSizeHigh | bh.nFileSizeLow ? "nonzero" : "0", bh.nNumberOfLinks, bh.nFileIndexHigh | bh.nFileIndexLow ? "nonzero" : "0");
    printf("\n");
    DWORD high = 0xCDCDCDCD;
    SetLastError(0xDEAD);
    DWORD low = GetFileSize(h, &high);
    printf("  GetFileSize %s high %s err %lu\n", low == INVALID_FILE_SIZE ? "INVALID" : low ? "nonzero" : "0", high == 0xCDCDCDCD ? "untouched" : high ? "nonzero" : "0", GetLastError());
    WCHAR fs[64] = L"", label[64] = L"";
    DWORD serial = 0, component = 0, flags = 0;
    SetLastError(0xDEAD);
    ok = GetVolumeInformationByHandleW(h, label, 64, &serial, &component, &flags, fs, 64);
    printf("  GetVolumeInformationByHandleW %d err %lu fs \"%ls\" component %lu flags %08lx\n", ok, ok ? 0 : GetLastError(), fs, component, flags);
    WCHAR final[MAX_PATH] = L"";
    SetLastError(0xDEAD);
    DWORD n = GetFinalPathNameByHandleW(h, final, MAX_PATH, 0);
    printf("  GetFinalPathNameByHandleW %lu err %lu \"%ls\"\n", n, n ? 0 : GetLastError(), n ? L"(path)" : L"");
    ioctl(h, "IOCTL_STORAGE_CHECK_VERIFY", IOCTL_STORAGE_CHECK_VERIFY, NULL, 0, 0);
    ioctl(h, "IOCTL_STORAGE_CHECK_VERIFY2", IOCTL_STORAGE_CHECK_VERIFY2, NULL, 0, 0);
    ioctl(h, "IOCTL_DISK_CHECK_VERIFY", IOCTL_DISK_CHECK_VERIFY, NULL, 0, 0);
    ioctl(h, "IOCTL_STORAGE_GET_DEVICE_NUMBER", IOCTL_STORAGE_GET_DEVICE_NUMBER, NULL, 0, sizeof(STORAGE_DEVICE_NUMBER));
    ioctl(h, "IOCTL_STORAGE_GET_DEVICE_NUMBER", IOCTL_STORAGE_GET_DEVICE_NUMBER, NULL, 0, 4);
    ioctl(h, "IOCTL_DISK_GET_DRIVE_GEOMETRY", IOCTL_DISK_GET_DRIVE_GEOMETRY, NULL, 0, sizeof(DISK_GEOMETRY));
    ioctl(h, "IOCTL_DISK_GET_DRIVE_GEOMETRY", IOCTL_DISK_GET_DRIVE_GEOMETRY, NULL, 0, 4);
    ioctl(h, "IOCTL_DISK_GET_DRIVE_GEOMETRY_EX", IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, NULL, 0, 256);
    ioctl(h, "IOCTL_DISK_GET_LENGTH_INFO", IOCTL_DISK_GET_LENGTH_INFO, NULL, 0, sizeof(GET_LENGTH_INFORMATION));
    ioctl(h, "IOCTL_DISK_GET_PARTITION_INFO_EX", IOCTL_DISK_GET_PARTITION_INFO_EX, NULL, 0, sizeof(PARTITION_INFORMATION_EX));
    ioctl(h, "IOCTL_DISK_IS_WRITABLE", IOCTL_DISK_IS_WRITABLE, NULL, 0, 0);
    ioctl(h, "IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS", IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, NULL, 0, sizeof(VOLUME_DISK_EXTENTS));
    ioctl(h, "IOCTL_STORAGE_GET_HOTPLUG_INFO", IOCTL_STORAGE_GET_HOTPLUG_INFO, NULL, 0, sizeof(STORAGE_HOTPLUG_INFO));
    STORAGE_PROPERTY_QUERY q = {StorageDeviceProperty, PropertyStandardQuery};
    ioctl(h, "IOCTL_STORAGE_QUERY_PROPERTY", IOCTL_STORAGE_QUERY_PROPERTY, &q, sizeof q, 1024);
    ioctl(h, "FSCTL_IS_VOLUME_MOUNTED", FSCTL_IS_VOLUME_MOUNTED, NULL, 0, 0);
    ioctl(h, "FSCTL_GET_NTFS_VOLUME_DATA", FSCTL_GET_NTFS_VOLUME_DATA, NULL, 0, sizeof(NTFS_VOLUME_DATA_BUFFER));
    ioctl(h, "FSCTL_GET_NTFS_VOLUME_DATA", FSCTL_GET_NTFS_VOLUME_DATA, NULL, 0, sizeof(NTFS_VOLUME_DATA_BUFFER) + sizeof(NTFS_EXTENDED_VOLUME_DATA));
    ioctl(h, "FSCTL_GET_NTFS_VOLUME_DATA", FSCTL_GET_NTFS_VOLUME_DATA, NULL, 0, 4);
    ioctl(h, "unknown 0x00090FFC", 0x00090FFC, NULL, 0, 0);
    /* Reads: a whole sector, a part of one; never a write. */
    static BYTE sector[4096];
    for (DWORD size = 512; size; size = size == 512 ? 100 : 0) {
        DWORD got = 0xCDCDCDCD;
        memset(sector, 0, sizeof sector);
        SetFilePointer(h, 0, NULL, FILE_BEGIN);
        SetLastError(0xDEAD);
        ok = ReadFile(h, sector, size, &got, NULL);
        printf("  ReadFile %lu -> %d err %lu got %lu oem \"%.8s\"\n", size, ok, ok ? 0 : GetLastError(), got, ok && got >= 11 ? (char *)sector + 3 : "");
    }
    CloseHandle(h);
}

static void attributes(void) {
    static const WCHAR *names[] = {L"\\\\.\\C:", L"\\\\.\\C:\\", L"\\\\.\\Q:", L"\\\\.\\PhysicalDrive0", L"C:\\c:"};
    for (int i = 0; i < sizeof names / sizeof *names; i++) {
        SetLastError(0xDEAD);
        DWORD a = GetFileAttributesW(names[i]);
        printf(" GetFileAttributesW %ls -> %08lx err %lu\n", names[i], a, a == INVALID_FILE_ATTRIBUTES ? GetLastError() : 0);
    }
}

/* Round 2014 (`vol1990.exe attrs2014`): what GetFileAttributesW/A/ExW and
 * FindFirstFileW/A/ExW say of device paths: a volume, its root, the disk,
 * the NUL and CON devices, a device and a drive not there. */
static void devices2014(void) {
    static const WCHAR *names[] = {
        L"\\\\.\\C:", L"\\\\.\\c:", L"\\\\.\\C:\\", L"\\\\.\\C:\\*", L"\\\\.\\C:\\Windows", L"\\\\.\\Q:", L"\\\\.\\C", L"\\\\?\\C:", L"\\\\?\\C:\\",
        L"\\\\.\\PhysicalDrive0", L"\\\\.\\PhysicalDrive9", L"\\\\.\\NUL", L"\\\\.\\nul", L"\\\\.\\CON", L"\\\\.\\COM1", L"\\\\.\\NoSuchDevice",
        L"NUL", L"CON", L"C:\\nul", L"C:\\Windows\\nul.txt", L"\\\\?\\NUL",
        /* A colon after the drive: a stream's name (round 2014's second part). */
        L"C:\\c:", L"C:\\c:x", L"C:\\Windows:", L"C:\\Windows:x", L"C:\\Windows::$DATA", L"C:\\Windows\\win.ini:x",
        L"C:\\Windows\\win.ini::$DATA", L"C:\\Windows\\win.ini:", L"C:\\Windows\\nofile:x", L"C:\\nodir\\a:",
    };
    for (int i = 0; i < sizeof names / sizeof *names; i++) {
        const WCHAR *n = names[i];
        char a[MAX_PATH];
        WideCharToMultiByte(CP_ACP, 0, n, -1, a, sizeof a, NULL, NULL);
        SetLastError(0xDEAD);
        DWORD w = GetFileAttributesW(n);
        printf(" dev %ls GetFileAttributesW -> %08lx err %lu\n", n, w, w == INVALID_FILE_ATTRIBUTES ? GetLastError() : 0);
        SetLastError(0xDEAD);
        w = GetFileAttributesA(a);
        printf(" dev %ls GetFileAttributesA -> %08lx err %lu\n", n, w, w == INVALID_FILE_ATTRIBUTES ? GetLastError() : 0);
        WIN32_FILE_ATTRIBUTE_DATA d;
        memset(&d, 0xCC, sizeof d);
        SetLastError(0xDEAD);
        BOOL ok = GetFileAttributesExW(n, GetFileExInfoStandard, &d);
        printf(" dev %ls GetFileAttributesExW -> %d err %lu attrs %08lx size %s\n", n, ok, ok ? 0 : GetLastError(), d.dwFileAttributes,
               ok ? (d.nFileSizeLow || d.nFileSizeHigh ? "nonzero" : "0") : (d.nFileSizeLow == 0xCCCCCCCC ? "untouched" : "changed"));
        WIN32_FIND_DATAW f;
        memset(&f, 0xCC, sizeof f);
        SetLastError(0xDEAD);
        HANDLE h = FindFirstFileW(n, &f);
        printf(" dev %ls FindFirstFileW -> %s err %lu", n, h == INVALID_HANDLE_VALUE ? "fail" : "handle", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
        if (h != INVALID_HANDLE_VALUE) {
            printf(" attrs %08lx name \"%ls\"", f.dwFileAttributes, f.cFileName);
            FindClose(h);
        } else
            printf(" data %s", f.dwFileAttributes == 0xCCCCCCCC ? "untouched" : "changed");
        printf("\n");
        WIN32_FIND_DATAA fa;
        memset(&fa, 0xCC, sizeof fa);
        SetLastError(0xDEAD);
        h = FindFirstFileA(a, &fa);
        printf(" dev %ls FindFirstFileA -> %s err %lu", n, h == INVALID_HANDLE_VALUE ? "fail" : "handle", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
        if (h != INVALID_HANDLE_VALUE) {
            printf(" attrs %08lx name \"%s\"", fa.dwFileAttributes, fa.cFileName);
            FindClose(h);
        }
        printf("\n");
        memset(&f, 0xCC, sizeof f);
        SetLastError(0xDEAD);
        h = FindFirstFileExW(n, FindExInfoStandard, &f, FindExSearchNameMatch, NULL, 0);
        printf(" dev %ls FindFirstFileExW -> %s err %lu", n, h == INVALID_HANDLE_VALUE ? "fail" : "handle", h == INVALID_HANDLE_VALUE ? GetLastError() : 0);
        if (h != INVALID_HANDLE_VALUE) {
            printf(" attrs %08lx name \"%ls\"", f.dwFileAttributes, f.cFileName);
            FindClose(h);
        }
        printf("\n");
    }
}

/* Round 2035 (`vol1990.exe find2035`): what the search FindFirstFileW(A)
 * of `NUL`, `CON` and `C:\nul` gives besides the attributes and name
 * (round 2014): the sizes, the times (zero or not), the 8.3 name, what
 * FindNextFileW says, and FindClose. */
static void find2035(void) {
    static const WCHAR *names[] = {L"NUL", L"CON", L"C:\\nul", L"nul", L"Nul"};
    for (int i = 0; i < sizeof names / sizeof *names; i++) {
        WIN32_FIND_DATAW f;
        memset(&f, 0xCC, sizeof f);
        HANDLE h = FindFirstFileW(names[i], &f);
        printf(" find %ls -> %s attrs %08lx size %lu:%lu times %d %d %d reserved %lx:%lx name \"%ls\" alt \"%ls\"\n", names[i], h == INVALID_HANDLE_VALUE ? "fail" : "handle", f.dwFileAttributes,
               f.nFileSizeHigh, f.nFileSizeLow, !!(f.ftCreationTime.dwLowDateTime | f.ftCreationTime.dwHighDateTime), !!(f.ftLastAccessTime.dwLowDateTime | f.ftLastAccessTime.dwHighDateTime),
               !!(f.ftLastWriteTime.dwLowDateTime | f.ftLastWriteTime.dwHighDateTime), f.dwReserved0, f.dwReserved1, f.cFileName, f.cAlternateFileName);
        if (h == INVALID_HANDLE_VALUE)
            continue;
        SetLastError(0xDEAD);
        BOOL next = FindNextFileW(h, &f);
        printf(" find %ls FindNextFileW -> %d err %lu\n", names[i], next, next ? 0 : GetLastError());
        SetLastError(0xDEAD);
        BOOL closed = FindClose(h);
        printf(" find %ls FindClose -> %d err %lu\n", names[i], closed, closed ? 0 : GetLastError());
        SetLastError(0xDEAD);
        closed = FindClose(h);
        printf(" find %ls FindClose again -> %d err %lu\n", names[i], closed, closed ? 0 : GetLastError());
    }
}

static int round2014, round2035;

static void run(const char *who) {
    BOOL admin = FALSE;
    BYTE sid[SECURITY_MAX_SID_SIZE];
    DWORD size = sizeof sid;
    CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, sid, &size);
    CheckTokenMembership(NULL, sid, &admin);
    printf("%s: administrator %d\n", who, admin);
    if (round2035) {
        find2035();
        return;
    }
    if (round2014) {
        devices2014();
        return;
    }
    opens();
    queries(L"\\\\.\\C:", 0);
    queries(L"\\\\.\\C:", READ_CONTROL);
    queries(L"\\\\.\\C:", FILE_READ_ATTRIBUTES);
    queries(L"\\\\.\\C:", GENERIC_READ);
    queries(L"\\\\.\\PhysicalDrive0", 0);
    queries(L"\\\\.\\PhysicalDrive0", GENERIC_READ);
    attributes();
}

int main(int argc, char **argv) {
    round2014 = argc > 1 && !strcmp(argv[1], "attrs2014");
    round2035 = argc > 1 && !strcmp(argv[1], "find2035");
    run("elevated");
    HANDLE token, restricted, imp;
    BYTE sid[SECURITY_MAX_SID_SIZE];
    DWORD size = sizeof sid;
    CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, sid, &size);
    SID_AND_ATTRIBUTES disable = {sid, 0};
    OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &token);
    if (!CreateRestrictedToken(token, DISABLE_MAX_PRIVILEGE | LUA_TOKEN, 1, &disable, 0, NULL, 0, NULL, &restricted)) {
        printf("CreateRestrictedToken failed %lu\n", GetLastError());
        return 1;
    }
    if (!DuplicateToken(restricted, SecurityImpersonation, &imp) || !SetThreadToken(NULL, imp)) {
        printf("impersonation failed %lu\n", GetLastError());
        return 1;
    }
    run("unprivileged");
    RevertToSelf();
    return 0;
}
