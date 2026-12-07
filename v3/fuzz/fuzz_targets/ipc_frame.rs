//! Any bytes on the pipe: never a panic, and what is accepted can be written back.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut input = data;
    while let Ok(envelope) = charon_core::ipc::read(&mut input) {
        let mut out = Vec::new();
        charon_core::ipc::write(&mut out, &envelope).expect("an accepted frame fits");
    }
});
