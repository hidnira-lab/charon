// Needs `protoc` on the PATH (or PROTOC set).
fn main() {
    prost_build::compile_protos(&["../../proto/charon/v1/charon.proto"], &["../../proto"])
        .expect("compile charon.proto");
}
