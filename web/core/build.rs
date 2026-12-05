fn main() {
    let out_dir = format!("{}/protos", std::env::var("OUT_DIR").unwrap());
    std::fs::create_dir_all(&out_dir).unwrap();
    // The application's own definitions, so both ends read the same messages.
    println!("cargo:rerun-if-changed=../../libs/hbb_common/protos/rendezvous.proto");
    println!("cargo:rerun-if-changed=../../libs/base/protos/message.proto");
    protobuf_codegen::Codegen::new()
        .pure()
        .out_dir(out_dir)
        .inputs([
            "../../libs/hbb_common/protos/rendezvous.proto",
            "../../libs/base/protos/message.proto",
        ])
        .include("../../libs/hbb_common/protos")
        .include("../../libs/base/protos")
        .run()
        .expect("Codegen failed.");
}
