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
    bail, pq_kx, pq_sign,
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
    let signed_params = sign::sign(&payload, sign_sk);
    // SRM7: the same parameters under the server's ML-DSA-65 identity. A client that knows the
    // server's pin takes the offer only with it; RustDesk's clients ignore both fields.
    let (pq_sign_pk, pq_signature) = match pq_sign::Identity::cached(&sign_sk.0) {
        Some(identity) => (
            identity.public_key().to_vec(),
            identity.sign(pq_sign::SERVER_KX_DOMAIN, &signed_params),
        ),
        None => Default::default(),
    };
    let message = KeyExchange {
        keys: vec![sign::sign(&pk, sign_sk).into()],
        version: KX_VERSION_LATEST,
        signed_params: signed_params.into(),
        pq_sign_pk: pq_sign_pk.into(),
        pq_signature: pq_signature.into(),
        ..Default::default()
    };
    (message, Offer { pk, sk, pq })
}

/// What a client makes of the ML-DSA-65 part of a server's offer (SRM7). With a pin, the offer
/// must carry the pinned key and that key's signature of the signed parameters: `Ok(true)`,
/// or the exchange is refused. Without a pin nothing says whose key it would be: `Ok(false)`,
/// and the server is known by its Ed25519 key alone.
pub fn check_offer_identity(offer: &KeyExchange, pin: Option<&[u8]>) -> ResultType<bool> {
    let Some(pin) = pin else {
        return Ok(false);
    };
    if !pq_sign::pinned(pin, &offer.pq_sign_pk) {
        bail!("Key exchange refused: the server did not show its post-quantum identity key");
    }
    if !pq_sign::verify(
        &offer.pq_sign_pk,
        pq_sign::SERVER_KX_DOMAIN,
        &offer.signed_params,
        &offer.pq_signature,
    ) {
        bail!("Key exchange refused: the server's post-quantum signature does not verify");
    }
    Ok(true)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinned_server_is_taken_only_with_its_post_quantum_signature() {
        let (_, sk) = sign::gen_keypair();
        let identity = pq_sign::Identity::from_ed25519(&sk.0).unwrap();
        let pin = pq_sign::pin(identity.public_key());
        let (message, _) = offer(&sk);
        assert_eq!(&message.pq_sign_pk[..], identity.public_key());
        assert!(check_offer_identity(&message, Some(&pin)).unwrap());
        // Nobody to hold the server to: its Ed25519 key alone names it.
        assert!(!check_offer_identity(&message, None).unwrap());

        let refused = |m: &KeyExchange| check_offer_identity(m, Some(&pin)).is_err();
        // A RustDesk server, or someone who took the fields out.
        let mut stripped = message.clone();
        stripped.pq_sign_pk = Default::default();
        stripped.pq_signature = Default::default();
        assert!(refused(&stripped));
        let mut unsigned = message.clone();
        unsigned.pq_signature = Default::default();
        assert!(refused(&unsigned));
        // Another server's key and signature, each valid for itself.
        let (other, _) = offer(&sign::gen_keypair().1);
        assert!(refused(&other));
        // The pinned server's signature under other parameters.
        let (again, _) = offer(&sk);
        let mut moved = message.clone();
        moved.signed_params = again.signed_params.clone();
        assert!(refused(&moved));
        let mut wrong_key = message.clone();
        wrong_key.pq_sign_pk = other.pq_sign_pk.clone();
        assert!(refused(&wrong_key));
    }
}
