#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_crdt::Mutation;

fuzz_target!(|data: &[u8]| {
    if let Ok(mutation) = Mutation::decode(data) {
        assert_eq!(mutation.encode().as_deref(), Ok(data));
    }
});
