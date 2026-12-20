---
program: ac575-winget.ps1
issues: [575]
prints: "(#575) what winget 1.11 leaves for a portable package and what winget upgrade changes: for jq (a single ..."
kept_as: []
---

# ac575-winget: `ac575-winget.ps1`

| Program | Prints | Kept as |
| --- | --- | --- |
| `ac575-winget.ps1` (`-Round upgrade`, `inuse`, `byhand`; PowerShell, no build) | (#575) what winget 1.11 leaves for a portable package and what `winget upgrade` changes: for jq (a single portable exe) and ripgrep (a zip with a nested portable), the uninstall key's values, the files of the package folder (with hashes), the Links folder's links and their targets, the user's PATH, after installing the second-newest version, after `winget upgrade` and after `winget uninstall`; the upgrade while the old version runs, and whether a running exe and its folder can be renamed or deleted; ripgrep updated by hand as the App Center does it (new archive unpacked over the folder, winget's `.db` left, link repointed, `DisplayVersion` set) and what `winget list`, `upgrade` and `uninstall` then do. What it showed (run 50526863101 and 50527113118, Windows Server 2025): see `apps/app-center/src/portable.rs`'s module comment; a running program blocks winget's upgrade ("Access is denied" deleting it) and nothing changes, though Windows lets a running exe and its folder be renamed; after the update by hand winget lists the new version and offers no upgrade, but refuses to uninstall ("it has been modified") until `--force` | not kept (winget's output); pinned by `portable::tests` and `installed_programs`' `a_winget_portable_entry_tells_its_folder_and_kind` |
