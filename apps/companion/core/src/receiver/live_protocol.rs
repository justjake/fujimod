use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::io::{Read, Write};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type HmacSha256 = Hmac<Sha256>;

const LABEL: &[u8] = b"FujiMod REC plain v1";
const TAG_SIZE: usize = 16;

pub struct Session {
    key: [u8; 32],
    challenges: [u8; 64],
}

impl Session {
    pub fn new(key: &[u8; 32], challenges: &[u8; 64]) -> Self {
        Self {
            key: *key,
            challenges: *challenges,
        }
    }

    fn mac(&self, record: u32, data: &[u8]) -> HmacSha256 {
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC accepts a 32-byte key");
        mac.update(LABEL);
        mac.update(&self.challenges[..32]);
        mac.update(&self.challenges[32..]);
        mac.update(&record.to_be_bytes());
        mac.update(data);
        mac
    }

    pub fn send(&self, stream: &mut impl Write, record: u32, data: &[u8]) -> Result<()> {
        let digest = self.mac(record, data).finalize().into_bytes();
        stream.write_all(data)?;
        stream.write_all(&digest[..TAG_SIZE])?;
        Ok(())
    }

    pub fn read(&self, stream: &mut impl Read, record: u32, size: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![0; size + TAG_SIZE];
        stream.read_exact(&mut bytes)?;
        let (data, tag) = bytes.split_at(size);
        self.mac(record, data)
            .verify_truncated_left(tag)
            .map_err(|_| "Invalid transfer record")?;
        bytes.truncate(size);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plaintext_is_visible_and_tampering_is_rejected() {
        let key = std::array::from_fn(|index| index as u8);
        let challenges = std::array::from_fn(|index| index as u8 + 32);
        let session = Session::new(&key, &challenges);
        let plaintext = b"\xff\xd8\xffplain JPEG bytes";
        let expected_tag = [
            0x65, 0xea, 0x1c, 0xf7, 0x4d, 0xc4, 0x50, 0x70, 0x82, 0x0e, 0xb6, 0x16, 0x90, 0xdb,
            0x6b, 0x2d,
        ];
        let mut wire = vec![];
        session.send(&mut wire, 7, plaintext).unwrap();
        let mut expected = plaintext.to_vec();
        expected.extend(expected_tag);
        assert_eq!(wire, expected);

        assert_eq!(
            session.read(&mut &wire[..], 7, plaintext.len()).unwrap(),
            plaintext
        );
        let mut altered_plaintext = wire.clone();
        altered_plaintext[3] ^= 1;
        assert!(
            session
                .read(&mut &altered_plaintext[..], 7, plaintext.len())
                .is_err()
        );
        let mut altered_tag = wire;
        *altered_tag.last_mut().unwrap() ^= 1;
        assert!(
            session
                .read(&mut &altered_tag[..], 7, plaintext.len())
                .is_err()
        );
    }
}
