---
program: crypt431.c oid431.c ini431.c adv431.c
issues: [431]
prints: "what IE5's CryptoAPI DLLs ask of CRYPT32 (#431): CryptFindOIDInfo by OID, name, ALG_ID (each group) and ..."
kept_as:
  - crates/otw-win32-crypto/src/win32/crypt32_oid.rs
  - crates/otw-win32-core/src/win32/profile.rs
  - crates/otw-win32-msi/src/win32/inf.rs
---

# crypt431: `crypt431.c`, `oid431.c`, `ini431.c`, `adv431.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `crypt431.c`, `oid431.c`, `ini431.c` (32-bit; workflow `crypt431.yml`) | what IE5's CryptoAPI DLLs ask of CRYPT32 (#431): CryptFindOIDInfo by OID, name, ALG_ID (each group) and signature key, CryptEnumOIDInfo's groups, CertOIDToAlgId and CertAlgIdToOID; the LRU cache's callbacks in order (which entry a full cache lets go, what a flush with flag 4 and a free with flags 0 tell), I_CryptGetDefaultCryptProv by ALG_ID; OID function sets (the same handle per name, which encodings and OIDs find an installed function, `#n`), CryptGetDefaultOIDDllList's sizes and ERROR_MORE_DATA, CryptEnumOIDFunction's values, CryptSIPRetrieveSubjectGuid of a PE, a cabinet, MZ alone, a Java class and text, CryptSIPLoad; and WritePrivateProfileSection with lines without `=` (written as given, not keys). Runs 50564645323, 50564722802 and 50565164113 (Server 2022 and 2025, the same answers) | inline, in the tests of `crates/otw-win32-crypto/src/win32/crypt32_oid.rs`, `crypt32_oidfunc_tests.rs`, `crypt32_private_tests.rs` (`the_cache_does_what_windows_did`) and `crates/otw-win32-core/src/win32/profile.rs` (`a_written_section_keeps_its_lines_as_given`) |
| `crypt431.c`, `oid431.c`, `ini431.c`, `adv431.c` (32-bit; workflow `crypt431.yml`, one program a run) | what IE5's CryptoAPI DLLs ask of CRYPT32 (#431): CryptFindOIDInfo by OID, name, ALG_ID (each group) and signature key, CryptEnumOIDInfo's groups, CertOIDToAlgId and CertAlgIdToOID; the LRU cache's callbacks in order (which entry a full cache lets go, what a flush with flag 4 and a free with flags 0 tell), I_CryptGetDefaultCryptProv by ALG_ID; OID function sets (the same handle per name, which encodings and OIDs find an installed function, `#n`), CryptGetDefaultOIDDllList's sizes and ERROR_MORE_DATA, CryptEnumOIDFunction's values, CryptSIPRetrieveSubjectGuid of a PE, a cabinet, MZ alone, a Java class and text, CryptSIPLoad; WritePrivateProfileSection with lines without `=` (written as given, not keys); ADVPACK's CustomDestination of a registry value ending in `;`, `\;` or `\` (cut off; a `;` inside kept), of a folder that is not there (flags 1 and 5: the default; 0x10: the value). Runs 50564645323, 50564722802, 50565164113 and 50566569985 (Server 2022 and 2025, the same answers) | inline, in the tests of `crates/otw-win32-crypto/src/win32/crypt32_oid.rs`, `crypt32_oidfunc_tests.rs`, `crypt32_private_tests.rs` (`the_cache_does_what_windows_did`) and `crates/otw-win32-core/src/win32/profile.rs` (`a_written_section_keeps_its_lines_as_given`), `crates/otw-win32-msi/src/win32/inf.rs` (`copy_lists_their_destinations_and_command_sections`) |
