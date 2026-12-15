//! FujiMod v1 recipe and settings links. No camera connection is needed.
#![forbid(unsafe_code)]

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use heatshrink::{Finish, Poll, decoder::HeatshrinkDecoder, encoder::HeatshrinkEncoder};
use qrcodegen::{QrCode, QrCodeEcc};
use sha2::{Digest, Sha256};
use thiserror::Error;

const RECIPE: &str = "https://fujimod.com/recipe#?v1=";
const SETTINGS: &str = "https://fujimod.com/settings#?v1=";
pub const MAX_JSON: usize = 2048;
const MAX_COMPRESSED: usize = MAX_JSON * 9 / 8;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    #[error("expected a FujiMod v1 recipe or settings link")]
    Link,
    #[error("invalid settings ID")]
    Id,
    #[error("payload exceeds the camera's document limit")]
    Size,
    #[error("invalid compressed payload")]
    Compression,
    #[error("expected a UTF-8 JSON object")]
    Document,
    #[error("link does not fit a QR symbol at medium error correction")]
    Symbol,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Recipe,
    Settings { id: String },
}

/// A sharing document. Validates the envelope and JSON structure only. The
/// receiving camera checks field support and asks the user to review changes.
#[derive(Clone, PartialEq, Eq)]
pub struct Document {
    kind: Kind,
    json: String,
}

impl Kind {
    fn check(&self) -> Result<(), Error> {
        if let Self::Settings { id } = self
            && (!(1..=64).contains(&id.len())
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
        {
            return Err(Error::Id);
        }
        Ok(())
    }
}

impl Document {
    /// Construct a new link from a FujiMod SD card document. Minify without
    /// reordering fields or rewriting string escapes and numeric literals.
    pub fn new(kind: Kind, json: &str) -> Result<Self, Error> {
        kind.check()?;
        let mut compact = Vec::new();
        let (mut quoted, mut escape) = (false, false);
        for b in json.bytes() {
            if !quoted && matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                continue;
            }
            if compact.len() == MAX_JSON {
                return Err(Error::Size);
            }
            compact.push(b);
            if escape {
                escape = false;
            } else if b == b'"' {
                quoted = !quoted;
            } else if quoted && b == b'\\' {
                escape = true;
            }
        }
        if !serde_json::from_str::<serde_json::Value>(json).is_ok_and(|v| v.is_object()) {
            return Err(Error::Document);
        }
        Ok(Self {
            kind,
            json: String::from_utf8(compact).map_err(|_| Error::Document)?,
        })
    }
    pub fn kind(&self) -> &Kind {
        &self.kind
    }
    /// Exact decoded bytes, including the original field order.
    pub fn json(&self) -> &str {
        &self.json
    }

    /// A remembered settings approval is scoped to the ID and exact JSON.
    /// This fingerprint alone does not authorize application.
    pub fn settings_fingerprint(&self) -> Option<[u8; 32]> {
        let Kind::Settings { id } = &self.kind else {
            return None;
        };
        Some(
            Sha256::new()
                .chain_update(id.as_bytes())
                .chain_update([0])
                .chain_update(self.json.as_bytes())
                .finalize()
                .into(),
        )
    }
    pub fn link(&self) -> Result<String, Error> {
        let payload = URL_SAFE_NO_PAD.encode(compress(self.json.as_bytes())?);
        Ok(match &self.kind {
            Kind::Recipe => format!("{RECIPE}{payload}"),
            Kind::Settings { id } => format!("{SETTINGS}{payload}&id={id}"),
        })
    }
    /// The host renders these modules with a four-module white quiet zone.
    pub fn symbol(&self) -> Result<QrCode, Error> {
        QrCode::encode_text(&self.link()?, QrCodeEcc::Medium).map_err(|_| Error::Symbol)
    }
    /// Parse text from the platform scanner. Never open the URL or apply it.
    pub fn parse(link: &str) -> Result<Self, Error> {
        if link.len() > SETTINGS.len() + MAX_COMPRESSED * 4 / 3 + 4 + 64 {
            return Err(Error::Size);
        }
        let (kind, payload) = if let Some(text) = link.strip_prefix(RECIPE) {
            (Kind::Recipe, text)
        } else if let Some(text) = link.strip_prefix(SETTINGS) {
            let (text, id) = text.split_once("&id=").ok_or(Error::Id)?;
            (Kind::Settings { id: id.to_owned() }, text)
        } else {
            return Err(Error::Link);
        };
        kind.check()?;
        if payload.len() > MAX_COMPRESSED * 4 / 3 {
            return Err(Error::Size);
        }
        let data = URL_SAFE_NO_PAD.decode(payload).map_err(|_| Error::Link)?;
        let bytes = expand(&data)?;
        let json = String::from_utf8(bytes).map_err(|_| Error::Document)?;
        if !serde_json::from_str::<serde_json::Value>(&json).is_ok_and(|v| v.is_object()) {
            return Err(Error::Document);
        }
        Ok(Self { kind, json })
    }
}

fn compress(mut input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut encoder = HeatshrinkEncoder::<9, 4, 1024>::new();
    let mut output = vec![0; MAX_COMPRESSED + 1];
    let mut used = 0;
    loop {
        if input.is_empty() {
            if encoder.finish() == Finish::Done {
                break;
            }
        } else {
            let n = encoder.sink(input).map_err(|_| Error::Compression)?;
            if n == 0 {
                return Err(Error::Compression);
            }
            input = &input[n..];
        }
        let poll = encoder
            .poll(&mut output[used..])
            .map_err(|_| Error::Compression)?;
        used += poll.bytes_written();
        if used > MAX_COMPRESSED || matches!(poll, Poll::More(_)) {
            return Err(Error::Size);
        }
    }
    output.truncate(used);
    Ok(output)
}

fn expand(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut decoder = HeatshrinkDecoder::<9, 4, MAX_COMPRESSED, 512>::new();
    if input.is_empty() || decoder.sink(input).map_err(|_| Error::Compression)? != input.len() {
        return Err(Error::Compression);
    }
    let mut output = vec![0; MAX_JSON + 1];
    let poll = decoder.poll(&mut output).map_err(|_| Error::Compression)?;
    if poll.bytes_written() > MAX_JSON || matches!(poll, Poll::More(_)) {
        return Err(Error::Size);
    }
    if decoder.finish() != Finish::Done {
        return Err(Error::Compression);
    }
    output.truncate(poll.bytes_written());
    Ok(output)
}
