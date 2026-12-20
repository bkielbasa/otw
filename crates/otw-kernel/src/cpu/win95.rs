//! The Win95 loader state genuine KERNEL32 expects.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Initialise the Win95 globals that the real loader passes to KERNEL32's
/// private boot entry point. The values are synthetic, but every API called
/// by the guest remains genuine KERNEL32 machine code.
pub(super) fn init_win95_state<'a>(process: &Image, uc: &mut Unicorn<'a, ()>, state: &Rc<RefCell<RunState<'a>>>) -> Result<(), RunError> {
    map_in(uc, state, WIN95_STATE_BASE as u64, WIN95_STATE_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping Win95 loader state", error))?;
    let state = vec![0u8; WIN95_STATE_SIZE as usize];
    uc.mem_write(WIN95_STATE_BASE as u64, &state)
        .map_err(|error| RunError::Unicorn("clearing Win95 loader state", error))?;
    // The PEB NT programs find at FS:[0x30] (+0x3000): its ProcessParameters
    // an all-zero RTL_USER_PROCESS_PARAMETERS in the block's tail (the UCRT
    // reads its flags as a program ends).
    uc.mem_write((WIN95_STATE_BASE + 0x3000 + 0x10) as u64, &(WIN95_STATE_BASE + 0x3600).to_le_bytes())
        .map_err(|error| RunError::Unicorn("initialising the PEB", error))?;

    // Build a cyclic free list for KERNEL32's private thunk allocator. Genuine
    // code allocates four blocks, writes encoded handles into them and frees
    // them again; a real Win95 thread receives this list from the loader.
    for index in 0..LOCAL_HANDLE_COUNT {
        let block = LOCAL_HANDLE_LIST_BASE + (index * 8) as u32;
        let next = if index + 1 == LOCAL_HANDLE_COUNT {
            LOCAL_HANDLE_LIST_BASE
        } else {
            block + 8
        };
        uc.mem_write(block as u64, &next.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing synthetic thunk free list", error))?;
    }

    // bffbc27c points at a holder whose first dword is the process database
    // pointer; bff7a84f (used by GetModuleHandle-style paths) dereferences it
    // and walks the module list. A zeroed PDB makes the walk return "not
    // found" instead of faulting.
    let pdb = WIN95_STATE_BASE;
    let pdb_holder = WIN95_STATE_BASE + 0x100;
    let module_holder = WIN95_STATE_BASE + 0x200;
    let thunk_table = WIN95_STATE_BASE + 0x300;
    let command_line_fallback = WIN95_STATE_BASE + 0x400;
    let heap_holder = WIN95_STATE_BASE + 0x500;
    let system_directory = WIN95_STATE_BASE + 0x600;
    let module_database = WIN95_STATE_BASE + 0x800;
    let resource_table = WIN95_STATE_BASE + 0xa00;
    let vmm_list = WIN95_STATE_BASE + 0xc00;
    let command_line = process.command_line_va;
    // Private KERNEL32 module helpers dereference the PDB's first field before
    // decrementing a refcount at PDB+0x10. A self-reference keeps that walk in
    // synthetic state instead of faulting at address zero.
    uc.mem_write(pdb as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic PDB self-reference", error))?;
    // Private process-snapshot helpers copy PDB+0x60 into their output record
    // and then dereference it at +0x28. Self-reference keeps that walk inside
    // synthetic state.
    uc.mem_write((pdb + 0x60) as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic PDB snapshot pointer", error))?;
    // GetCommandLineA reads PDB+0xbc, falling back to *(PDB+0x40)+8.
    uc.mem_write((pdb + 0xbc) as u64, &command_line.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic command line pointer", error))?;
    uc.mem_write((pdb + 0x40) as u64, &command_line_fallback.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic command line holder", error))?;
    uc.mem_write(
        (command_line_fallback + 8) as u64,
        &command_line.to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic command line fallback", error))?;
    // GlobalAlloc/LocalAlloc read the process heap descriptor from PDB+0x18.
    uc.mem_write((pdb + 0x18) as u64, &heap_holder.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic heap pointer", error))?;
    uc.mem_write(pdb_holder as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic PDB pointer", error))?;
    uc.mem_write(module_holder as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic module pointer", error))?;
    // bffbc294 is the synthetic module database consulted by private KERNEL32
    // query helpers. The real one carries the 16-bit module signature 'HI' at
    // offset 0x72; without it KERNEL32 treats the pointer as invalid.
    uc.mem_write((module_database + 0x72) as u64, b"HI".as_slice())
        .map_err(|error| RunError::Unicorn("writing synthetic module signature", error))?;
    // bff78120 passes module_database+0x4c as a refcounted handle to
    // bff74340, which decrements [handle+0x10].
    uc.mem_write(
        (module_database + 0x4c) as u64,
        &module_database.to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic module handle", error))?;
    // Make bff7435b accept the synthetic module immediately, avoiding its
    // private VMM service 0x2a001d path.
    uc.mem_write((module_database + 0x08) as u64, &pdb.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic module owner", error))?;
    // The private allocator treats +0x08 as a list head and +0x10 as the next
    // block pointer. A self-terminating list makes the walk return failure
    // instead of dereferencing an uninitialised pointer.
    uc.mem_write(
        (module_database + 0x10) as u64,
        &(module_database + 0x0c).to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic module list end", error))?;
    // Setting flag bit 0 skips the refcounted handle release at bff7811b;
    // leaving bit 0x40 clear avoids the private VMM allocation service.
    uc.mem_write((module_database + 0x70) as u64, &0x49u32.to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic module flags", error))?;

    // bffbc1e0 is the resource table consulted when KERNEL32 resolves a
    // resource in its own module. A synthetic empty table makes the lookup
    // return "not found" instead of dereferencing the uninitialised pointer.
    uc.mem_write(
        resource_table as u64,
        &(resource_table + 0x10).to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic resource table", error))?;
    uc.mem_write(
        (resource_table + 0x14) as u64,
        &(resource_table + 0x100).to_le_bytes(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic resource base", error))?;

    // bffbf77c heads a VMM-maintained list of system objects. An empty list
    // makes private KERNEL32 state snapshots skip the optional object walk.
    uc.mem_write(vmm_list as u64, &(vmm_list + 0x04).to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic VMM list", error))?;
    uc.mem_write((vmm_list + 0x04) as u64, &(vmm_list + 0x08).to_le_bytes())
        .map_err(|error| RunError::Unicorn("writing synthetic VMM list node", error))?;

    // Private KERNEL32 registry helpers read the system directory string from
    // bffbfb10 and call lstrlenA on it; the real loader fills this during boot.
    uc.mem_write(system_directory as u64, b"C:\\WINDOWS\\SYSTEM\0".as_slice())
        .map_err(|error| RunError::Unicorn("writing synthetic system directory", error))?;

    // KERNEL32's generated 16/32-bit thunks index this table with a small
    // selector number (typically 0x38). Keep every entry mapped and valid.
    let table = vec![WIN95_STATE_BASE; 0x100];
    uc.mem_write(
        thunk_table as u64,
        &table
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .map_err(|error| RunError::Unicorn("writing synthetic thunk table", error))?;

    let modules = &process.modules;
    let module = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case("kernel32.dll"));
    let Some(module) = module else {
        return Ok(());
    };
    for (rva, value) in [
        // KERNEL32's own module handle and its synthetic resource table.
        (0x4c016, module.image.image_base),
        (0x4c1e0, resource_table),
        (0x4f77c, vmm_list),
        (0x4c278, pdb_holder),
        (0x4c27c, pdb_holder),
        (0x4c280, module_holder),
        (0x4c44c, thunk_table),
        (0x4fb10, system_directory),
        (0x4c294, module_database),
    ] {
        let va = module.image.image_base.wrapping_add(rva);
        uc.mem_write(va as u64, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing Win95 KERNEL32 globals", error))?;
    }

    // USER32's private flat-thunk patcher copies a template into its .data
    // section and reads the selector table pointer from [thunk - 0x3a]. The
    // real loader fills that slot; point it at the synthetic table so the
    // generated thunk can index it without touching unmapped low memory.
    if let Some(user32) = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case("user32.dll"))
    {
        for rva in [0x701c, 0x7090] {
            let slot = user32.image.image_base.wrapping_add(rva);
            uc.mem_write(slot as u64, &thunk_table.to_le_bytes())
                .map_err(|error| RunError::Unicorn("writing USER32 thunk table pointer", error))?;
        }
    }
    if let Some(gdi32) = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case("gdi32.dll"))
    {
        let slot = gdi32.image.image_base.wrapping_add(0x1b01c);
        uc.mem_write(slot as u64, &thunk_table.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing GDI32 thunk table pointer", error))?;
    }
    Ok(())
}
