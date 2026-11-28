//! Data execution prevention in the host runner: a 32-bit program marked
//! NX_COMPAT runs code in memory it made executable but is stopped when it
//! runs its stack; one not marked runs both (see scripts/build-dep-pe.py).

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const DEPNX_EXE: &[u8] = include_bytes!("../binaries/guests/DEPNX.EXE");
const DEPOLD_EXE: &[u8] = include_bytes!("../binaries/guests/DEPOLD.EXE");

fn exit_code(bytes: &[u8]) -> u32 {
    let image = PeImage::parse(bytes.to_vec()).expect("DEP guest must parse");
    let vm = Vm::new(image).expect("DEP guest must map");
    vm.run().expect("DEP guest must exit").exit_code
}

#[test]
fn data_does_not_run_in_programs_that_opt_in() {
    assert!(PeImage::parse(DEPNX_EXE.to_vec()).unwrap().wants_dep());
    assert_eq!(exit_code(DEPNX_EXE), 0xC000_0005);
}

#[test]
fn old_programs_may_run_their_data() {
    assert!(!PeImage::parse(DEPOLD_EXE.to_vec()).unwrap().wants_dep());
    assert_eq!(exit_code(DEPOLD_EXE), 0x1_1234);
}
