fn main() {
    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc not available");
    let mut cfg = prost_build::Config::new();
    cfg.protoc_executable(protoc);
    cfg.compile_protos(&["../proto/nexus.proto"], &["../proto"])
        .expect("failed to compile nexus.proto");
    println!("cargo:rerun-if-changed=../proto/nexus.proto");
}
