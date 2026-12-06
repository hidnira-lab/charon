// On Android, link libxray.so (built from ../../xray-android) from jniLibs.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../android/app/src/main/jniLibs/arm64-v8a"
        );
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rerun-if-changed={dir}/libxray.so");
    }
}
