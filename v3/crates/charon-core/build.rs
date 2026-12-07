// Needs `protoc` on the PATH (or PROTOC set).
fn main() {
    let descriptors =
        std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("charon.bin");
    prost_build::Config::new()
        .file_descriptor_set_path(&descriptors)
        .compile_protos(&["../../proto/charon/v1/charon.proto"], &["../../proto"])
        .expect("compile charon.proto");
    // The JSON form of the messages, the same one Go's protojson reads: scenario files use it.
    pbjson_build::Builder::new()
        .register_descriptors(&std::fs::read(&descriptors).unwrap())
        .unwrap()
        .preserve_proto_field_names()
        .emit_fields()
        .build(&[".charon.v1"])
        .expect("generate protobuf JSON");
}
