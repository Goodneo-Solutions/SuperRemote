fn main() {
    hbb_common::gen_version();
    session_messages();
}

/// SuperRemote: the messages of a session, which the share reader speaks with a device.
fn session_messages() {
    println!("cargo:rerun-if-changed=../libs/base/protos/message.proto");
    let out_dir = format!("{}/protos", std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::create_dir_all(&out_dir).expect("the folder of the generated messages");
    protobuf_codegen::Codegen::new()
        .pure()
        .out_dir(out_dir)
        .inputs(["../libs/base/protos/message.proto"])
        .include("../libs/base/protos")
        .customize(protobuf_codegen::Customize::default().tokio_bytes(true))
        .run()
        .expect("message.proto");
}
