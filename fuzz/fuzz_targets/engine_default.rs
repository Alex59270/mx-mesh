#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_fuzz::{run, Profile};

fuzz_target!(|data: &[u8]| {
    run(Profile::Default, data);
});
