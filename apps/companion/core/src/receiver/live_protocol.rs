use prost::{Message, bytes::Bytes};
include!(concat!(env!("OUT_DIR"), "/fujimod.sync.rec.rs"));
pub use frame::Body;

const MAX_FRAME: usize = 131_136;
pub const CHUNK: usize = 131_072;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::io::{Read, Write};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Debug)]
pub enum WireError {
    Oversized,
    BadLength,
    BadTag,
}
impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Oversized => "Oversized REC frame",
            Self::BadLength => "Invalid REC length",
            Self::BadTag => "Invalid transfer record",
        })
    }
}
impl std::error::Error for WireError {}

type HmacSha256 = Hmac<Sha256>;

const LABEL: &[u8] = b"Fujimod REC";
const TAG_SIZE: usize = 16;

fn tagged(record: u32) -> bool {
    matches!(record, 0..=2 | u32::MAX)
}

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

    pub fn send(&self, stream: &mut impl Write, record: u32, body: Option<Body>) -> Result<()> {
        if tagged(record) {
            self.send_control(stream, record, body)
        } else {
            self.write_frame(
                stream,
                record,
                Frame {
                    body,
                    ..Default::default()
                },
                false,
            )
        }
    }

    pub fn send_control(
        &self,
        stream: &mut impl Write,
        record: u32,
        body: Option<Body>,
    ) -> Result<()> {
        self.write_frame(
            stream,
            record,
            Frame {
                body,
                ..Default::default()
            },
            true,
        )
    }

    #[cfg(test)]
    pub fn send_contact(&self, stream: &mut impl Write, record: u32, frame: Frame) -> Result<()> {
        self.write_frame(stream, record, frame, true)
    }

    fn write_frame(
        &self,
        stream: &mut impl Write,
        record: u32,
        frame: Frame,
        signed: bool,
    ) -> Result<()> {
        let size = frame.encoded_len();
        if size > MAX_FRAME {
            return Err(WireError::Oversized.into());
        }
        let mut wire = Vec::with_capacity(size + 3 + if signed { TAG_SIZE } else { 0 });
        frame.encode_length_delimited(&mut wire)?;
        if signed {
            let digest = self
                .mac(record, &wire[wire.len() - size..])
                .finalize()
                .into_bytes();
            wire.extend_from_slice(&digest[..TAG_SIZE]);
        }
        stream.write_all(&wire)?;
        Ok(())
    }

    pub fn read(
        &self,
        stream: &mut impl Read,
        record: u32,
        mut observed: impl FnMut(usize),
    ) -> Result<Option<Body>> {
        if tagged(record) {
            let wire = read_frame(stream)?;
            self.verify(stream, record, &wire)?;
            return Ok(Frame::decode(wire)?.body);
        }
        let mut wire = frame_buffer(stream)?;
        let mut filled = 0;
        while filled < wire.len() {
            match stream.read(&mut wire[filled..]) {
                Ok(0) => return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into()),
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
            if filled < wire.len()
                && let Some(bytes) = jpeg_prefix(&wire[..filled], wire.len())
            {
                observed(bytes);
            }
        }
        Ok(Frame::decode(Bytes::from(wire))?.body)
    }

    pub fn verify(&self, stream: &mut impl Read, record: u32, wire: &[u8]) -> Result<()> {
        let mut tag = [0; TAG_SIZE];
        stream.read_exact(&mut tag)?;
        self.mac(record, wire)
            .verify_truncated_left(&tag)
            .map_err(|_| WireError::BadTag)?;
        Ok(())
    }
}

// Keep the exact delimited payload for authentication. Prost shares the
// allocation for JPEG fields.
fn jpeg_prefix(prefix: &[u8], length: usize) -> Option<usize> {
    // Count only an unambiguous Frame.jpeg that spans the entire record.
    // Other field layouts go through normal Prost decoding at frame end.
    let mut payload = prefix;
    let key = prost::encoding::decode_key(&mut payload).ok()?;
    if key != (1, prost::encoding::WireType::LengthDelimited) {
        return None;
    }
    let size = prost::decode_length_delimiter(&mut payload).ok()?;
    (size <= CHUNK && size + prefix.len() - payload.len() == length && !payload.is_empty())
        .then_some(payload.len())
}

pub fn read_frame(stream: &mut impl Read) -> Result<Bytes> {
    let mut wire = frame_buffer(stream)?;
    stream.read_exact(&mut wire)?;
    Ok(wire.into())
}

fn frame_buffer(stream: &mut impl Read) -> Result<Vec<u8>> {
    let mut prefix = [0; 3];
    for i in 0..prefix.len() {
        stream.read_exact(&mut prefix[i..=i])?;
        if prefix[i] < 128 {
            let size = prost::decode_length_delimiter(&prefix[..=i])?;
            if size > MAX_FRAME {
                return Err(WireError::Oversized.into());
            }
            return Ok(vec![0; size]);
        }
    }
    Err(WireError::BadLength.into())
}

#[cfg(test)]
pub fn send_unknown_advisory(stream: &mut impl Write) -> Result<()> {
    // Frame.advisory containing only an unrecognized field 99.
    stream.write_all(&[5, 0x12, 3, 0x98, 6, 1])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_record_counts_only_jpeg_payload() {
        let session = Session::new(&[0; 32], &[0; 64]);
        for (body, expected) in [
            (
                Body::Jpeg(Bytes::from(vec![7; 512])),
                vec![125, 253, 381, 509],
            ),
            (
                Body::Advisory(Advisory {
                    depth: Some(4),
                    ..Default::default()
                }),
                vec![],
            ),
        ] {
            let mut wire = Vec::new();
            session.send(&mut wire, 3, Some(body.clone())).unwrap();
            let mut input = &wire[..];
            let mut reads = Vec::new();
            let decoded = session
                .read(&mut ShortReads(&mut input), 3, |bytes| reads.push(bytes))
                .unwrap();
            assert_eq!(decoded, Some(body));
            assert_eq!(reads, expected);
        }
        assert_eq!(jpeg_prefix(&[0x12, 4, 1], 6), None);
        assert_eq!(jpeg_prefix(&[0x0a, 4, 1], 8), None);
        assert_eq!(jpeg_prefix(&[0x0a, 0x80], 515), None);
    }

    struct ShortReads<'a>(&'a mut &'a [u8]);
    impl Read for ShortReads<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = out.len().min(128);
            self.0.read(&mut out[..n])
        }
    }

    #[test]
    fn jpeg_decode_shares_the_frame_allocation() {
        let wire = Bytes::from(vec![10, 4, 0xff, 0xd8, 0xff, 0xd9]);
        let Some(Body::Jpeg(jpeg)) = Frame::decode(wire.clone()).unwrap().body else {
            panic!("Expected JPEG");
        };
        assert_eq!(jpeg.as_ptr(), wire[2..].as_ptr());
    }

    #[test]
    fn control_records_match_independent_hmac_vectors() {
        let key = std::array::from_fn(|index| index as u8);
        let challenges = std::array::from_fn(|index| index as u8 + 32);
        let session = Session::new(&key, &challenges);
        for (record, body, tag) in [
            (
                0,
                None,
                [
                    22, 79, 186, 178, 180, 172, 152, 9, 210, 190, 135, 137, 120, 10, 237, 230,
                ],
            ),
            (
                1,
                Some(Body::Offer(Offer::default())),
                [
                    154, 75, 252, 143, 207, 35, 234, 34, 164, 3, 206, 178, 25, 154, 244, 14,
                ],
            ),
            (
                2,
                Some(Body::Decision(Decision::Want as i32)),
                [
                    168, 146, 132, 90, 148, 213, 35, 5, 80, 198, 77, 98, 27, 45, 197, 124,
                ],
            ),
            (
                u32::MAX,
                Some(Body::Decision(Decision::Stored as i32)),
                [
                    232, 230, 151, 16, 86, 109, 146, 44, 90, 65, 21, 173, 225, 114, 83, 235,
                ],
            ),
        ] {
            let mut wire = Vec::new();
            session.send(&mut wire, record, body.clone()).unwrap();
            assert_eq!(&wire[1 + wire[0] as usize..], &tag);
            assert_eq!(session.read(&mut &wire[..], record, |_| {}).unwrap(), body);
            wire[1] ^= 1;
            assert_eq!(
                session
                    .read(&mut &wire[..], record, |_| {})
                    .unwrap_err()
                    .to_string(),
                "Invalid transfer record"
            );
        }
    }

    #[test]
    fn stream_is_only_delimited_protobuf() {
        let session = Session::new(&[7; 32], &[4; 64]);
        let mut wire = Vec::new();
        session
            .send(&mut wire, 3, Some(Body::Jpeg(Bytes::from_static(b"abc"))))
            .unwrap();
        session
            .send(
                &mut wire,
                u32::MAX - 1,
                Some(Body::Advisory(Advisory {
                    depth: Some(1),
                    paused: None,
                    ..Default::default()
                })),
            )
            .unwrap();
        assert_eq!(wire, [5, 10, 3, 97, 98, 99, 4, 18, 2, 8, 1]);
        let mut input = wire.as_slice();
        assert!(matches!(
            session.read(&mut input, 3, |_| {}).unwrap(),
            Some(Body::Jpeg(_))
        ));
        assert!(matches!(
            session.read(&mut input, u32::MAX - 1, |_| {}).unwrap(),
            Some(Body::Advisory(_))
        ));
        assert!(input.is_empty());
    }

    #[test]
    fn bounded_delimiter_and_unknown_advisory() {
        let session = Session::new(&[7; 32], &[4; 64]);
        for (prefix, error) in [
            ([0xc1, 0x80, 8], "Oversized REC frame"),
            ([0x80; 3], "Invalid REC length"),
        ] {
            assert_eq!(
                session
                    .read(&mut &prefix[..], 3, |_| {})
                    .unwrap_err()
                    .to_string(),
                error
            );
        }
        let mut wire = vec![];
        send_unknown_advisory(&mut wire).unwrap();
        assert_eq!(
            session.read(&mut &wire[..], 3, |_| {}).unwrap(),
            Some(Body::Advisory(Advisory::default()))
        );
    }
}
