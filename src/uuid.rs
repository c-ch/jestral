use blake3::Hasher;
use uuid::{Builder, Uuid};

pub const ARTIST: &str = "jestral artist v1";
pub const RELEASE: &str = "jestral release v1";
pub const RELEASE_MBID: &str = "jestral release musicbrainz-id v1";
pub const RECORDING: &str = "jestral recording v1";
pub const RECORDING_MBID: &str = "jestral recording musicbrainz-track-id v1";
pub const RECORDING_PATH: &str = "jestral recording path v1";
const DISAMBIGUATE: &str = "jestral disambiguate v1";

pub fn v8(context: &str, bytes: &[u8]) -> Uuid {
    let mut hasher = UuidHasher::new(context);
    hasher.bytes(bytes);
    hasher.finish()
}

pub fn disambiguate(uuid: Uuid, attempt: u64) -> Uuid {
    let mut hasher = UuidHasher::new(DISAMBIGUATE);
    hasher.bytes(uuid.as_bytes());
    hasher.u64(attempt);
    hasher.finish()
}

pub struct UuidHasher(Hasher);

impl UuidHasher {
    pub fn new(context: &str) -> Self {
        Self(Hasher::new_derive_key(context))
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.0.update(value);
    }

    pub fn u64(&mut self, value: u64) {
        self.0.update(&value.to_be_bytes());
    }

    pub fn i64(&mut self, value: i64) {
        self.0.update(&value.to_be_bytes());
    }

    pub fn opt_i64(&mut self, value: Option<i64>) {
        match value {
            Some(value) => {
                self.0.update(&[1]);
                self.i64(value);
            }
            None => {
                self.0.update(&[0]);
            }
        }
    }

    pub fn str(&mut self, value: &str) {
        self.u64(value.len() as u64);
        self.0.update(value.as_bytes());
    }

    pub fn opt_str(&mut self, value: Option<&str>) {
        match value {
            Some(value) => {
                self.0.update(&[1]);
                self.str(value);
            }
            None => {
                self.0.update(&[0]);
            }
        }
    }

    pub fn opt_str_list(&mut self, value: Option<&[String]>) {
        match value {
            Some(items) => {
                self.0.update(&[1]);
                self.u64(items.len() as u64);
                for item in items {
                    self.str(item);
                }
            }
            None => {
                self.0.update(&[0]);
            }
        }
    }

    pub fn finish(self) -> Uuid {
        let hash = self.0.finalize();
        let bytes: [u8; 16] = hash.as_bytes()[..16]
            .try_into()
            .unwrap_or_else(|_| unreachable!("BLAKE3 yields 32 bytes"));
        Builder::from_custom_bytes(bytes).into_uuid()
    }
}

#[cfg(test)]
mod tests {
    use uuid::{Variant, Version};

    use super::*;

    #[test]
    fn v8_sets_rfc_version_and_variant() {
        let id = v8(ARTIST, b"daft punk");
        assert_eq!(id.get_version(), Some(Version::Custom));
        assert_eq!(id.get_variant(), Variant::RFC4122);
        assert_eq!(id, v8(ARTIST, b"daft punk"));
        assert_ne!(id, v8(RELEASE, b"daft punk"));
    }

    #[test]
    fn field_boundaries_prevent_collisions() {
        let mut a = UuidHasher::new(RELEASE);
        a.str("ab");
        a.str("c");

        let mut b = UuidHasher::new(RELEASE);
        b.str("a");
        b.str("bc");

        assert_ne!(a.finish(), b.finish());

        let mut some_empty = UuidHasher::new(RELEASE);
        some_empty.opt_str(Some(""));

        let mut none = UuidHasher::new(RELEASE);
        none.opt_str(None);

        assert_ne!(some_empty.finish(), none.finish());
    }
}
