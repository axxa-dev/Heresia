//! What the store and the application's updates trust: two Ed25519 PUBLIC keys, one per purpose.
//!
//! A public key is not a secret and is committed. While one is `None` what it would verify is not
//! set up and everything it would accept is refused: there is no fallback that accepts something
//! unsigned or self-signed, because a fallback is the one thing an attacker would ask for. Setting a
//! key is a deliberate source change made with the output of `cargo xtask store-keygen` or
//! `cargo xtask update-keygen`.
//!
//! What is signed begins with a context line, so a signature made for one kind of document is never
//! a signature of the other, even if one key were ever used for both.

use languages::title;
/// Signs the approval of one extension version (`approval.json` of a release
/// `extension/<id>/v<version>`). `None` until the maintainer's key exists.
pub const STORE_PUBLIC_KEY: Option<[u8; 32]> = None;

/// Signs the list of one release of the application, per channel. `None` until a key exists for
/// that channel: a build of a channel without one never updates itself.
pub const UPDATE_PUBLIC_KEYS: [(&str, Option<[u8; 32]>); 3] = [
    ("stable", None),
    ("pre", None),
    (
        "dev",
        Some([
            130, 114, 199, 61, 71, 37, 9, 208, 88, 195, 61, 142, 197, 13, 93, 164, 122, 197, 71,
            159, 30, 107, 144, 83, 240, 103, 207, 242, 19, 41, 188, 208,
        ]),
    ),
];

/// The context line an extension approval is signed after.
pub const APPROVAL_CONTEXT: &[u8] = b"heresia-extension-approval-v1\n";
/// The context line an application release list is signed after.
pub const UPDATE_CONTEXT: &[u8] = b"heresia-sums-v1\n";

/// Why something from the store or an update was refused, in words this application chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal(pub &'static str);

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

/// One public key and the context it verifies under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    bytes: [u8; 32],
    context: &'static [u8],
}

impl Key {
    pub fn store(candidate: Option<[u8; 32]>) -> Result<Self, Refusal> {
        Ok(Self {
            bytes: candidate.ok_or(Refusal(title!(
                "The extension store is not set up in this build"
            )))?,
            context: APPROVAL_CONTEXT,
        })
    }

    pub fn update(candidate: Option<[u8; 32]>) -> Result<Self, Refusal> {
        Ok(Self {
            bytes: candidate.ok_or(Refusal(title!(
                "Application updates are not set up in this build"
            )))?,
            context: UPDATE_CONTEXT,
        })
    }

    /// Whether `signature` is this key's over the context line and `message`. Checked before a
    /// byte of `message` is read for anything else.
    pub fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        if signature.len() != 64 {
            return false;
        }
        let mut signed = Vec::with_capacity(self.context.len() + message.len());
        signed.extend_from_slice(self.context);
        signed.extend_from_slice(message);
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, self.bytes)
            .verify(&signed, signature)
            .is_ok()
    }
}

/// The channel this build follows, fixed when it is built (`HERESIA_UPDATE_CHANNEL`): `dev` for
/// development builds, `pre` for prereleases, anything else `stable`.
pub fn channel() -> &'static str {
    match option_env!("HERESIA_UPDATE_CHANNEL") {
        Some("dev") => "dev",
        Some("pre") => "pre",
        _ => "stable",
    }
}

/// The key the running build's channel verifies its updates with.
pub fn update_key() -> Result<Key, Refusal> {
    Key::update(
        UPDATE_PUBLIC_KEYS
            .iter()
            .find(|(channel, _)| *channel == self::channel())
            .and_then(|(_, key)| *key),
    )
}

#[cfg(any(test, all(feature = "store-demo", target_os = "linux")))]
pub(crate) mod testing {
    /// A throwaway signer for tests: a fixed seed that is not, and never becomes, a project key.
    pub(crate) fn sign(seed: u8, context: &[u8], message: &[u8]) -> ([u8; 32], Vec<u8>) {
        use ring::signature::KeyPair;
        let pair = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap();
        let mut signed = context.to_vec();
        signed.extend_from_slice(message);
        (
            pair.public_key().as_ref().try_into().unwrap(),
            pair.sign(&signed).as_ref().to_vec(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_key_nothing_is_set_up() {
        assert!(["stable", "pre", "dev"].contains(&channel()));
        assert_eq!(
            Key::store(None).err(),
            Some(Refusal("The extension store is not set up in this build"))
        );
        assert_eq!(
            Key::update(None).err(),
            Some(Refusal("Application updates are not set up in this build"))
        );
    }

    #[test]
    fn a_signature_holds_only_for_its_key_its_context_and_its_bytes() {
        let (public, signature) = testing::sign(7, APPROVAL_CONTEXT, b"approval");
        let key = Key::store(Some(public)).unwrap();
        assert!(key.verifies(b"approval", &signature));
        assert!(!key.verifies(b"approvaL", &signature));
        assert!(!key.verifies(b"approval", &signature[..63]));
        // The same key and bytes signed as an update list are not an approval, nor the reverse.
        let (_, as_update) = testing::sign(7, UPDATE_CONTEXT, b"approval");
        assert!(!key.verifies(b"approval", &as_update));
        assert!(
            !Key::update(Some(public))
                .unwrap()
                .verifies(b"approval", &signature)
        );
        let (other, _) = testing::sign(8, APPROVAL_CONTEXT, b"approval");
        assert!(
            !Key::store(Some(other))
                .unwrap()
                .verifies(b"approval", &signature)
        );
    }
}
