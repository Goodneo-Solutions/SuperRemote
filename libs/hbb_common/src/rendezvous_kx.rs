//! SuperRemote: the server's side of the key exchange between a client and a rendezvous or relay
//! server (docs/DESIGN.md §5.3).
//!
//! RustDesk's clients have this exchange for its commercial server; the open-source server has
//! none, so everything a client says to it — its ID, whom it asks for, the grant it shows —
//! travels in the clear. SuperRemote's server makes the exchange, and adds ML-KEM-768 to it as
//! the peers' exchange does: the server signs an X25519 key and an ML-KEM encapsulation key, the
//! client answers with a sealed key and a ciphertext, and both hash the two secrets into the
//! stream's keys. The client's side is `key_exchange` in the app's `common.rs`.

use crate::{
    bail, pq_kx,
    rendezvous_proto::{KeyExchange, KxParams},
    tcp::{Encrypt, KxTranscript, KX_PARAMS_DOMAIN, KX_VERSION_LATEST},
    ResultType,
};
use protobuf::Message;
use sodiumoxide::crypto::{box_, sign};

/// What the server keeps between its offer and the client's answer.
pub struct Offer {
    /// The X25519 key as it was signed: bit 255 set, which tells the client that the
    /// parameters are signed and must be checked.
    pk: [u8; box_::PUBLICKEYBYTES],
    sk: box_::SecretKey,
    pq: pq_kx::Responder,
}

/// The keys of the stream after the exchange. Sending and receiving are apart because a server
/// sends from wherever it must and reads in one place.
pub struct Keys {
    pub send: Encrypt,
    pub recv: Encrypt,
    pub post_quantum: bool,
}

/// The server's first message on a connection, signed with its key.
pub fn offer(sign_sk: &sign::SecretKey) -> (KeyExchange, Offer) {
    let (pk, sk) = box_::gen_keypair();
    let mut pk = pk.0;
    pk[31] |= 0x80;
    let pq = pq_kx::Responder::new();
    let params = KxParams {
        pk: pk.to_vec().into(),
        version: KX_VERSION_LATEST,
        pq_kem_pk: pq.encapsulation_key().to_vec().into(),
        ..Default::default()
    };
    let mut payload = KX_PARAMS_DOMAIN.to_vec();
    payload.extend_from_slice(&params.write_to_bytes().unwrap_or_default());
    let message = KeyExchange {
        keys: vec![sign::sign(&pk, sign_sk).into()],
        version: KX_VERSION_LATEST,
        signed_params: sign::sign(&payload, sign_sk).into(),
        ..Default::default()
    };
    (message, Offer { pk, sk, pq })
}

impl Offer {
    /// The stream's keys from the client's answer. With `require_post_quantum` a client that
    /// answers without a ciphertext (RustDesk's) is refused.
    pub fn accept(&self, answer: &KeyExchange, require_post_quantum: bool) -> ResultType<Keys> {
        if answer.keys.len() != 2 {
            bail!("key exchange refused: not an answer");
        }
        if answer.version == 0 || answer.version > KX_VERSION_LATEST {
            bail!("key exchange refused: version {} was not offered", answer.version);
        }
        let classic = Encrypt::decode(&answer.keys[1], &answer.keys[0], &self.sk)?;
        let post_quantum = !answer.pq_ciphertext.is_empty();
        let key = if post_quantum {
            self.pq.session_key(&classic, &answer.pq_ciphertext)?
        } else if require_post_quantum {
            bail!("key exchange refused: the client offered no post-quantum key exchange");
        } else {
            classic
        };
        let keys = Encrypt::new_split(
            key,
            false,
            &KxTranscript {
                initiator_pk: &answer.keys[0],
                responder_pk: &self.pk,
                advertised: KX_VERSION_LATEST,
                picked: answer.version,
            },
        )?;
        Ok(Keys { send: keys.clone(), recv: keys, post_quantum })
    }
}
