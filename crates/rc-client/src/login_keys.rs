//! Keys of an encrypted login, for both ends (client, and host of a local network world): X25519
//! agreement, one AES key per direction derived from it (HKDF-SHA256), a signature that proves to the
//! server that nothing was altered on the way, and the digest the session services compare.

use rc_net::StreamKey;
use rc_proto::varint::write_varint;
use rc_proto::{Decode, Encode, Reader};
use ring::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
use ring::{hkdf, hmac};

/// Name a server gives itself.
pub const SERVER_NAME: &str = "server";

/// What precedes the 32 bytes of an X25519 key in its DER form (`SubjectPublicKeyInfo`), the one sent.
const DER_HEADER: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x03, 0x21, 0x00];
const PUBLIC_KEY_LEN: usize = DER_HEADER.len() + 32;
/// Longest key field read.
const MAX_KEY_FIELD: usize = 384;
pub const SIGNATURE_LEN: usize = 32;

/// Follows the salt of the connection in that of the derivation (three big-endian integers).
const FIXED_SALT: [i64; 3] = [3195254534265565831, 8302438179253405948, 6794457759077931664];

/// What a server opens the encryption with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub salt: i64,
    pub server_name: String,
    /// Server's public key (DER).
    pub public_key: Vec<u8>,
    /// The server verifies the account with the session services.
    pub authenticate: bool,
}

impl Opening {
    pub fn read(r: &mut Reader<'_>) -> rc_proto::Result<Self> {
        let salt = i64::decode(r)?;
        let server_name = rc_proto::read_str(r, 20)?.to_owned();
        let public_key = read_public_key(r)?;
        Ok(Self { salt, server_name, public_key, authenticate: bool::decode(r)? })
    }

    pub fn write(&self, w: &mut Vec<u8>) {
        self.salt.encode(w);
        rc_proto::write_str(w, &self.server_name);
        write_public_key(w, &self.public_key);
        self.authenticate.encode(w);
    }
}

fn read_public_key(r: &mut Reader<'_>) -> rc_proto::Result<Vec<u8>> {
    let n = rc_proto::read_count(r, 1)?;
    if n > MAX_KEY_FIELD {
        return Err(rc_proto::Error::LengthOutOfRange { len: n as i64, max: MAX_KEY_FIELD });
    }
    Ok(r.take(n)?.to_vec())
}

fn write_public_key(w: &mut Vec<u8>, key: &[u8]) {
    write_varint(w, key.len() as i32);
    w.extend_from_slice(key);
}

/// Client's answer: its public key, then the signature, whose length is not written.
pub fn write_answer(w: &mut Vec<u8>, public_key: &[u8], signature: &[u8; SIGNATURE_LEN]) {
    write_public_key(w, public_key);
    w.extend_from_slice(signature);
}

pub fn read_answer(r: &mut Reader<'_>) -> rc_proto::Result<(Vec<u8>, [u8; SIGNATURE_LEN])> {
    let key = read_public_key(r)?;
    let mut signature = [0; SIGNATURE_LEN];
    signature.copy_from_slice(r.take(SIGNATURE_LEN)?);
    Ok((key, signature))
}

/// A key pair good for one login.
pub struct KeyPair {
    private: EphemeralPrivateKey,
    /// DER form, as sent.
    pub public: Vec<u8>,
}

impl KeyPair {
    pub fn generate() -> Result<Self, String> {
        let failed = |_| "key generation failed".to_owned();
        let private = EphemeralPrivateKey::generate(&X25519, &ring::rand::SystemRandom::new()).map_err(failed)?;
        let key = private.compute_public_key().map_err(failed)?;
        Ok(Self { private, public: [&DER_HEADER, key.as_ref()].concat() })
    }

    /// Bytes two key pairs share, each with the public key of the other.
    fn agree<T>(self, peer: &[u8], then: impl FnOnce(&[u8]) -> T) -> Result<T, String> {
        let key = peer.strip_prefix(&DER_HEADER).filter(|k| k.len() == PUBLIC_KEY_LEN - DER_HEADER.len());
        let key = key.ok_or("public key of an unknown form")?;
        agree_ephemeral(self.private, &UnparsedPublicKey::new(&X25519, key), then)
            .map_err(|_| "public key refused".to_owned())
    }
}

/// Everything the two ends draw from their agreement.
#[derive(Debug, PartialEq, Eq)]
pub struct LoginKeys {
    pub to_client: StreamKey,
    pub to_server: StreamKey,
    pub signature: [u8; SIGNATURE_LEN],
    /// Named to the session services by the client, then by the server.
    pub digest: String,
}

/// Client side: its public key, then the keys.
pub fn as_client(opening: &Opening, name: &str) -> Result<(Vec<u8>, LoginKeys), String> {
    let own = KeyPair::generate()?;
    let public = own.public.clone();
    let keys = own.agree(&opening.public_key, |shared| derive(shared, opening, name, &public))?;
    Ok((public, keys))
}

/// Server side, from the client's answer. An error if the signature is not the expected one.
pub fn as_server(
    own: KeyPair,
    opening: &Opening,
    name: &str,
    client_key: &[u8],
    signature: &[u8; SIGNATURE_LEN],
) -> Result<LoginKeys, String> {
    let keys = own.agree(client_key, |shared| derive(shared, opening, name, client_key))?;
    // Nothing secret leaks from the time this comparison takes: the key serves a single login.
    if keys.signature != *signature {
        return Err("signature mismatch".into());
    }
    Ok(keys)
}

fn derive(shared: &[u8], opening: &Opening, client_name: &str, client_key: &[u8]) -> LoginKeys {
    let mut salt = opening.salt.to_be_bytes().to_vec();
    salt.extend(FIXED_SALT.iter().flat_map(|v| v.to_be_bytes()));
    let secret = hkdf::Salt::new(hkdf::HKDF_SHA256, &salt).extract(shared);
    let names = format!("a={};b={client_name}", opening.server_name);
    let protocol = rc_packets::PROTOCOL;

    let to_client: [u8; 16] = expand(&secret, &format!("a_to_b;{names};protocol={protocol}"));
    let to_server: [u8; 16] = expand(&secret, &format!("b_to_a;{names};protocol={protocol}"));
    let sign = |purpose: &str, parts: &[&[u8]]| {
        let key: [u8; 32] = expand(&secret, &format!("{purpose};{names}"));
        hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &key), &parts.join(&b'+'))
    };
    let digest = sign("authenticate", &[&opening.public_key, client_key]);
    let signed = sign(
        "verify",
        &[
            &protocol.to_be_bytes(),
            &opening.salt.to_be_bytes(),
            &[if opening.authenticate { 1 } else { 2 }],
            opening.server_name.as_bytes(),
            &opening.public_key,
            client_name.as_bytes(),
            client_key,
        ],
    );
    let mut signature = [0; SIGNATURE_LEN];
    signature.copy_from_slice(signed.as_ref());
    let mut starts = Starts::new(&signature);
    LoginKeys {
        to_client: StreamKey { key: to_client, start: starts.next() },
        to_server: StreamKey { key: to_server, start: starts.next() },
        signature,
        digest: base32_hex(&digest.as_ref()[..25]),
    }
}

fn expand<const N: usize>(secret: &hkdf::Prk, purpose: &str) -> [u8; N] {
    struct Len(usize);
    impl hkdf::KeyType for Len {
        fn len(&self) -> usize {
            self.0
        }
    }
    let mut key = [0; N];
    // Fails only beyond 255 blocks of 32 bytes.
    let filled = secret.expand(&[purpose.as_bytes()], Len(N)).and_then(|okm| okm.fill(&mut key));
    debug_assert!(filled.is_ok());
    key
}

/// Starting registers of the two streams: Java's generator, seeded with Java's hash of the signature.
struct Starts(u64);

impl Starts {
    fn new(signature: &[u8]) -> Self {
        let hash = signature.iter().fold(1i32, |h, &b| h.wrapping_mul(31).wrapping_add(i32::from(b as i8)));
        Self((i64::from(hash) as u64 ^ 0x5_DEEC_E66D) & ((1 << 48) - 1))
    }

    fn next(&mut self) -> [u8; 16] {
        let mut out = [0; 16];
        for word in out.as_chunks_mut::<4>().0 {
            self.0 = self.0.wrapping_mul(0x5_DEEC_E66D).wrapping_add(11) & ((1 << 48) - 1);
            *word = ((self.0 >> 16) as u32).to_le_bytes();
        }
        out
    }
}

/// Five bits per character, digits then capitals; `bytes` holds a multiple of five.
fn base32_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() / 5 * 8);
    for group in bytes.as_chunks::<5>().0 {
        let v = group.iter().fold(0u64, |v, &b| v << 8 | u64::from(b));
        out.extend((0..8).rev().map(|i| char::from(b"0123456789ABCDEFGHIJKLMNOPQRSTUV"[(v >> (5 * i) & 31) as usize])));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn stream(key: &str, start: &str) -> StreamKey {
        StreamKey { key: hex(key).try_into().unwrap(), start: hex(start).try_into().unwrap() }
    }

    /// Values the official game computes for two fixed key pairs (protocol 779).
    #[test]
    fn same_keys_as_the_game() {
        let shared = hex("9e004098efc091d4ec2663b4e9f5cfd4d7064571690b4bea97ab146ab9f35056");
        let client = hex("302a300506032b656e0321000faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20");
        let mut opening = Opening {
            salt: 0x0123_4567_89ab_cdef,
            server_name: SERVER_NAME.into(),
            public_key: hex(
                "302a300506032b656e0321007b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13",
            ),
            authenticate: true,
        };
        let expected = LoginKeys {
            to_client: stream("cf3f7b49d05a62a3ee0bcc3050d5ee8b", "ecc76bf72874d1350b2ef2bf67baa270"),
            to_server: stream("086f555168b65d18129127a4d5134c7a", "1872ccc3896cc4d2148d663c67d898a8"),
            signature: hex("d5ff1324580c34fb5b1eca19781feaed37ab7789e5ee23ba8ce575dd5a8145f5").try_into().unwrap(),
            digest: "P6HCI8BK168L6312E976F2F6V7ABEE18FTGS7GTH".into(),
        };
        assert_eq!(derive(&shared, &opening, "Player_1", &client), expected);
        opening.authenticate = false;
        let expected = LoginKeys {
            to_client: stream("cf3f7b49d05a62a3ee0bcc3050d5ee8b", "688e5fa076ed8d63a6e13505bb20784a"),
            to_server: stream("086f555168b65d18129127a4d5134c7a", "e3f03aac762b17e09ee15e0294e5b7d1"),
            signature: hex("f4b8cf7970a31ffecd4b5b3bbb84fadab793a884464baba5901f12741c8549ef").try_into().unwrap(),
            digest: expected.digest,
        };
        assert_eq!(derive(&shared, &opening, "Player_1", &client), expected);
    }

    fn opening(own: &KeyPair) -> Opening {
        Opening { salt: 7, server_name: SERVER_NAME.into(), public_key: own.public.clone(), authenticate: true }
    }

    #[test]
    fn both_ends_agree() {
        let own = KeyPair::generate().unwrap();
        let mut w = Vec::new();
        opening(&own).write(&mut w);
        let read = Opening::read(&mut Reader::new(&w)).unwrap();
        assert_eq!(read, opening(&own));
        let (public, client) = as_client(&read, "Ann").unwrap();
        let mut w = Vec::new();
        write_answer(&mut w, &public, &client.signature);
        assert_eq!(w.len(), 1 + PUBLIC_KEY_LEN + SIGNATURE_LEN);
        let (key, signature) = read_answer(&mut Reader::new(&w)).unwrap();
        assert_eq!(as_server(own, &read, "Ann", &key, &signature).unwrap(), client);
    }

    /// Another name, another signature or a key that is none: refused, never a panic.
    #[test]
    fn an_altered_answer_is_refused() {
        let own = || KeyPair::generate().unwrap();
        let server = own();
        let o = opening(&server);
        let (public, keys) = as_client(&o, "Ann").unwrap();
        assert!(as_server(server, &o, "Bob", &public, &keys.signature).is_err());
        for bad in [&[][..], &DER_HEADER, &public[..PUBLIC_KEY_LEN - 1], &[0; PUBLIC_KEY_LEN]] {
            assert!(as_server(own(), &o, "Ann", bad, &keys.signature).is_err());
            assert!(as_client(&Opening { public_key: bad.to_vec(), ..o.clone() }, "Ann").is_err());
        }
        // The point every agreement of which is zero.
        let null = [&DER_HEADER[..], &[0; 32]].concat();
        assert!(as_client(&Opening { public_key: null, ..o }, "Ann").is_err());
        let mut long = Vec::new();
        write_public_key(&mut long, &[0; MAX_KEY_FIELD + 1]);
        assert!(read_answer(&mut Reader::new(&long)).is_err());
    }
}
