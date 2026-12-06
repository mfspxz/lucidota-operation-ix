//! Known-answer tests against upstream's deterministic v3 vectors
//! (`testdata/v3-vectors.json`, transcribed byte-for-byte from
//! `packages/core/src/v3/__tests__/testdata/v3-vectors.json` at pin
//! cddb2472; sha256 48f6bd71bb24cab6370044b827fbd90f01f9ea068f9648b8dd1edfc476442395).
//!
//! Every section of the file is exercised: identity, device, identityDoc,
//! circle, envelope, relayAuth, link. Valid objects must verify and must
//! re-create byte-identically; the sealed envelope must reproduce the
//! exact key and ciphertext.

use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::kdf::hkdf_sha256;
use p2p_crypto::x25519::x25519_public_key;
use p2p_wire::base::{circle_id_for, jws_hash, DAY};
use p2p_wire::device::{
    create_device_cert, device_keys_v3_from_secrets, verify_device_cert_v3, AllowlistSource,
};
use p2p_wire::envelope::{
    envelope_aad_v3, envelope_kdf_info_v3, open_box, seal_box_with, AadFields, OpenBoxParams,
    SealBoxParams,
};
use p2p_wire::identity::{
    backup_phrase_from_seed, display_fingerprint, identity_key_from_seed,
};
use p2p_wire::identitydoc::{create_identity_doc, verify_identity_doc, CreateIdentityDocParams};
use p2p_wire::link::{
    create_link_request, link_compare_code, link_id, link_mac_key, encode_link_code,
};
use p2p_wire::relay::{relay_auth_message, sign_relay_auth};
use p2p_wire::relayurl::canonical_relay_url;
use serde_json::Value;

const IAT: i64 = 1_800_000_000;

fn vectors() -> Value {
    serde_json::from_str(include_str!("testdata/v3-vectors.json")).unwrap()
}

fn hex_bytes(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn fill(n: usize, v: u8) -> Vec<u8> {
    vec![v; n]
}

#[test]
fn identity_vector() {
    let v = vectors();
    let id = &v["identity"];
    let seed = hex_bytes(id["ikSeedHex"].as_str().unwrap());
    assert_eq!(seed, fill(32, 1));
    let ik = identity_key_from_seed(&seed).unwrap();
    assert_eq!(b64u_encode(&ik.public_key), id["ikPub"].as_str().unwrap());
    assert_eq!(ik.user_id, id["userId"].as_str().unwrap());
    assert_eq!(
        display_fingerprint(&ik.user_id).unwrap(),
        id["displayFingerprint"].as_str().unwrap()
    );
    assert_eq!(
        backup_phrase_from_seed(&seed).unwrap(),
        id["backupPhrase"].as_str().unwrap()
    );
    assert_eq!(id["backupPhrase"].as_str().unwrap().split(' ').count(), 24);
}

#[test]
fn device_vector() {
    let v = vectors();
    let id = &v["identity"];
    let dev_v = &v["device"];
    let ik = identity_key_from_seed(&fill(32, 1)).unwrap();
    let dev = device_keys_v3_from_secrets(
        &ik.user_id,
        &hex_bytes(dev_v["spkSeedHex"].as_str().unwrap()),
        &hex_bytes(dev_v["kpkSecretHex"].as_str().unwrap()),
    )
    .unwrap();
    assert_eq!(b64u_encode(&dev.signing_public_key), dev_v["spk"].as_str().unwrap());
    assert_eq!(b64u_encode(&dev.agreement_public_key), dev_v["kpk"].as_str().unwrap());
    assert_eq!(dev.did, dev_v["did"].as_str().unwrap());
    // Re-creating the certificate reproduces upstream's bytes exactly.
    let cert = create_device_cert(
        &ik,
        &dev.signing_public_key,
        &dev.agreement_public_key,
        Some("laptop"),
        Some(IAT),
        Some(90 * DAY),
    )
    .unwrap();
    assert_eq!(cert, dev_v["cert"].as_str().unwrap());
    let _ = id;
}

#[test]
fn identity_doc_vector() {
    let v = vectors();
    let doc_v = &v["identityDoc"];
    let ik = identity_key_from_seed(&fill(32, 1)).unwrap();
    let dev = device_keys_v3_from_secrets(&ik.user_id, &fill(32, 2), &fill(32, 3)).unwrap();
    let cert = create_device_cert(
        &ik,
        &dev.signing_public_key,
        &dev.agreement_public_key,
        Some("laptop"),
        Some(IAT),
        Some(90 * DAY),
    )
    .unwrap();
    assert_eq!(
        canonical_relay_url(doc_v["relayInput"].as_str().unwrap()).unwrap(),
        doc_v["relayCanonical"].as_str().unwrap()
    );
    let doc = create_identity_doc(
        &ik,
        &CreateIdentityDocParams {
            ver: 1,
            prev: None,
            name: "tanner".into(),
            relays: vec![doc_v["relayCanonical"].as_str().unwrap().to_string()],
            devices: vec![dev.did.clone()],
            keyholders: vec![dev.did.clone()],
            by: dev.did.clone(),
            certs: Some(vec![cert.clone()]),
            proofs: None,
            profile: None,
            merge: None,
            rotation: None,
            dinfo: None,
            iat: Some(IAT),
            ttl_sec: Some(30 * DAY),
        },
    )
    .unwrap();
    assert_eq!(doc, doc_v["jws"].as_str().unwrap(), "document must be byte-identical");
    assert_eq!(jws_hash(&doc), doc_v["jwsHash"].as_str().unwrap());
    let verified = verify_identity_doc(&doc, Some(IAT + 60), None).unwrap();
    assert_eq!(verified.payload.iss, ik.user_id);
    // And the vector certificate verifies against the vector document (rule 6).
    let cert_v = verify_device_cert_v3(
        v["device"]["cert"].as_str().unwrap(),
        Some(IAT + 60),
        None,
        Some(&AllowlistSource::Jws(doc_v["jws"].as_str().unwrap().to_string())),
    )
    .unwrap();
    assert_eq!(cert_v.payload.did, dev.did);
}

#[test]
fn circle_vector() {
    let v = vectors();
    let c = &v["circle"];
    assert_eq!(
        circle_id_for(c["founder"].as_str().unwrap(), c["nonce"].as_str().unwrap()),
        c["cid"].as_str().unwrap()
    );
}

#[test]
fn envelope_vector() {
    let v = vectors();
    let e = &v["envelope"];
    let h = &e["header"];
    let fields = AadFields {
        from: h["from"].as_str().unwrap().to_string(),
        fdid: h["fdid"].as_str().unwrap().to_string(),
        to: h["to"].as_str().unwrap().to_string(),
        tdid: h["tdid"].as_str().unwrap().to_string(),
        own: h["own"].as_str().unwrap().to_string(),
        sid: h["sid"].as_str().unwrap().to_string(),
        seq: h["seq"].as_i64().unwrap(),
        ts: h["ts"].as_i64().unwrap(),
        kind: h["kind"].as_str().unwrap().to_string(),
    };
    let aad = envelope_aad_v3(&fields);
    assert_eq!(String::from_utf8(aad.clone()).unwrap(), e["aad"].as_str().unwrap());
    let info = envelope_kdf_info_v3(&fields.fdid, &fields.tdid);
    assert_eq!(String::from_utf8(info.clone()).unwrap(), e["kdfInfo"].as_str().unwrap());

    let dev = device_keys_v3_from_secrets(
        v["identity"]["userId"].as_str().unwrap(),
        &fill(32, 2),
        &fill(32, 3),
    )
    .unwrap();
    let recipient_kpk = b64u_decode(e["recipientKpk"].as_str().unwrap(), Some(32)).unwrap();
    let eph_secret = hex_bytes(e["ephSecretHex"].as_str().unwrap());
    let nonce = hex_bytes(e["nonceHex"].as_str().unwrap());
    // The derived key must match keyHex exactly.
    let mut ikm = p2p_crypto::x25519::x25519(&eph_secret, &recipient_kpk).unwrap();
    ikm.extend_from_slice(
        &p2p_crypto::x25519::x25519(&dev.agreement_secret_key, &recipient_kpk).unwrap(),
    );
    let key = hkdf_sha256(&ikm, &nonce, &info, 32);
    assert_eq!(key, hex_bytes(e["keyHex"].as_str().unwrap()), "envelope key schedule");

    let plaintext = e["plaintext"].as_str().unwrap();
    let bx = seal_box_with(
        &SealBoxParams {
            plaintext: plaintext.as_bytes(),
            recipient_kpk: &recipient_kpk,
            sender_agreement_secret_key: Some(&dev.agreement_secret_key),
            extra_ikm: None,
            info: &info,
            aad: &aad,
        },
        &eph_secret,
        &nonce,
    )
    .unwrap();
    assert_eq!(b64u_encode(&bx.ct), e["ct"].as_str().unwrap(), "sealed ciphertext bytes");
    assert_eq!(bx.epk, x25519_public_key(&eph_secret));
    // Opens with the recipient's secret (peer kpk secret = fill(32, 11)).
    let pt = open_box(
        &bx,
        &OpenBoxParams {
            recipient_agreement_secret_key: &fill(32, 11),
            sender_kpk: Some(&dev.agreement_public_key),
            extra_ikm: None,
            info: &info,
            aad: &aad,
        },
    )
    .unwrap();
    assert_eq!(String::from_utf8(pt).unwrap(), plaintext);
}

#[test]
fn relay_auth_vector() {
    let v = vectors();
    let ra = &v["relayAuth"];
    let relay = "wss://relay.example/v3";
    let msg = relay_auth_message(relay, "bm9uY2U");
    assert_eq!(String::from_utf8(msg).unwrap(), ra["message"].as_str().unwrap());
    let sig = sign_relay_auth(relay, "bm9uY2U", &fill(32, 2));
    assert_eq!(sig, ra["sig"].as_str().unwrap());
}

#[test]
fn link_vector() {
    let v = vectors();
    let l = &v["link"];
    let s = hex_bytes(l["secretHex"].as_str().unwrap());
    assert_eq!(s, fill(16, 4));
    assert_eq!(link_id(&s).unwrap(), l["lid"].as_str().unwrap());
    assert_eq!(link_mac_key(&s).unwrap(), hex_bytes(l["macKeyHex"].as_str().unwrap()));
    let relay = canonical_relay_url(v["identityDoc"]["relayInput"].as_str().unwrap()).unwrap();
    assert_eq!(encode_link_code(&s, &relay).unwrap(), l["code"].as_str().unwrap());
    let ik = identity_key_from_seed(&fill(32, 1)).unwrap();
    let dev = device_keys_v3_from_secrets(&ik.user_id, &fill(32, 2), &fill(32, 3)).unwrap();
    let x_pub = b64u_decode(l["xPub"].as_str().unwrap(), Some(32)).unwrap();
    assert_eq!(x_pub, x25519_public_key(&fill(32, 8)));
    let req = create_link_request(
        &s,
        &dev.signing_public_key,
        &dev.agreement_public_key,
        &x_pub,
        "laptop",
    )
    .unwrap();
    assert_eq!(req.to_value(), l["request"], "link request must match the vector exactly");
    assert_eq!(link_compare_code(&s, &dev.did).unwrap(), l["compareCode"].as_str().unwrap());
}
