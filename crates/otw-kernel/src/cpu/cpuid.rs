//! What the runner's emulated processor says of itself (CPUID, XGETBV), so
//! that IsProcessorFeaturePresent and KUSER_SHARED_DATA say the same (#2704).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::x64_features::x64_windows_features;
use core::cell::RefCell;
use unicorn_engine::{uc_error, Arch, Mode, Prot, RegisterX86, Unicorn};

const CPUID: [u8; 2] = [0x0F, 0xA2];
const XGETBV: [u8; 3] = [0x0F, 0x01, 0xD0];

/// EAX, EBX, ECX and EDX after `instruction` on a processor like the ones
/// programs run on, started with EAX and ECX as given.
fn ask(uc: &mut Unicorn<'_, ()>, instruction: &[u8], eax: u32, ecx: u32) -> Result<[u32; 4], uc_error> {
    let at = if instruction == CPUID { 0x1000 } else { 0x1010 };
    uc.mem_write(at, instruction)?;
    uc.reg_write(RegisterX86::RAX, eax.into())?;
    uc.reg_write(RegisterX86::RCX, ecx.into())?;
    uc.emu_start(at, at + instruction.len() as u64, 0, 1)?;
    let mut answer = [0; 4];
    for (value, register) in answer.iter_mut().zip([RegisterX86::RAX, RegisterX86::RBX, RegisterX86::RCX, RegisterX86::RDX]) {
        *value = uc.reg_read(register)? as u32;
    }
    Ok(answer)
}

/// The features (a mask of `PF_*` numbers) of the processor the runner
/// emulates; with `OTW_X86EMU=1` those of OTW's interpreter.
pub(crate) fn emulated_features() -> u64 {
    static FEATURES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *FEATURES.get_or_init(|| {
        if super::interpret::wanted() {
            return x64_windows_features(crate::x86emu::x64_cpuid, 0);
        }
        let engine = || -> Result<Unicorn<'static, ()>, uc_error> {
            let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64)?;
            uc.mem_map(0x1000, 0x1000, Prot::ALL)?;
            Ok(uc)
        };
        let Ok(mut uc) = engine() else {
            return x64_windows_features(|_, _| [0; 4], 0);
        };
        // (Where the engine has no CR4.OSXSAVE it is an illegal instruction.)
        let xcr0 = ask(&mut uc, &XGETBV, 0, 0).map_or(0, |a| u64::from(a[3]) << 32 | u64::from(a[0]));
        let uc = RefCell::new(uc);
        x64_windows_features(|leaf, subleaf| ask(&mut uc.borrow_mut(), &CPUID, leaf, subleaf).unwrap_or([0; 4]), xcr0)
    })
}
