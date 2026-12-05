//! The rustls provider every TLS and DTLS connection uses: post-quantum hybrid key exchange offered first, the
//! classic groups kept for servers without ML-KEM.

#[test]
fn post_quantum_hybrid_first_and_classic_kept() {
    let groups = hbb_common::tls::kx_group_names();
    assert_eq!(
        groups.first().map(String::as_str),
        Some("X25519MLKEM768"),
        "{:?}",
        groups
    );
    assert!(groups.iter().any(|group| group == "X25519"), "{:?}", groups);
}

#[test]
fn client_configs_build_on_the_installed_provider() {
    hbb_common::verifier::client_config(false).expect("verifying client config");
    hbb_common::verifier::client_config(true).expect("client config that accepts any certificate");
}
