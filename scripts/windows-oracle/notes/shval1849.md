---
program: shval1849.c
issues: [1849]
prints: "SHSetValueW and SHDeleteValueW: subkeys not there, types other than REG_SZ, NULL names, data and subkeys, deletes of what is not there, read back with RegGetValueW (#1849)"
kept_as: []
---

# shval1849: `shval1849.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `shval1849.c` (`cl /nologo /W3 /MT shval1849.c shlwapi.lib advapi32.lib`, x64 and x86; workflow `shval1849.yml` on branch `ci-1849`, Server 2025 and Server 2022 in a matrix) | Under HKCU\Software\OTW-shval1849: SHSetValueW into a subkey two levels below keys not there, with REG_SZ, REG_DWORD, REG_BINARY, a NULL name, NULL data, over a value, with a NULL and an empty subkey on an open key; SHDeleteValueW of a value, of it again, in a subkey not there, of the default value, of the last value; each status and what RegGetValueW reads back. | nothing (pinned by `modern::tests::sh_set_value_makes_the_subkeys_and_sh_delete_value_does_not`) |

What it showed (the four runs printed the same):

- SHSetValueW makes the subkey and every key above it that is not there, and sets a value of any type (REG_DWORD and REG_BINARY too, though the documentation names only REG_SZ), with the size given; a NULL name sets the default value; NULL data with size 0 sets an empty value; a second call replaces the value. A NULL or empty subkey sets the value in the key passed.
- SHDeleteValueW deletes the value (0), and a value no longer there is ERROR_FILE_NOT_FOUND (2); in a subkey not there it is 2 too and the subkey is not made. A NULL name deletes the default value. The key stays when its last value is deleted.

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51508557790 | 2026-12-24 | Server 2025 and Server 2022, x64 and x86, the same output for each | `ci-1849` (deleted) |
