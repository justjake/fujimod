use crate::{Error, Result, decompress, header_value};

/// A method-4 page: the stream is read in pages of this many encoded bytes, counted from the
/// start of the 20-byte header.
const PAGE: usize = 0x4000;
/// The longest literal run one token can carry.
const LONGEST_LITERAL: usize = 127;

/// One token of the output, as the decoded bytes it produces from `start`.
#[derive(Clone, Copy)]
struct Piece {
    start: usize,
    count: usize,
    /// `None` for a literal run, otherwise the back reference's distance.
    distance: Option<usize>,
}

impl Piece {
    fn size(self) -> usize {
        match self.distance {
            None => 1 + self.count,
            Some(_) => 2,
        }
    }
}

/// Replace a method-4 stream's decoded bytes, retaining valid original matches.
///
/// A changed match becomes a literal run. Later matches are checked against the
/// replacement bytes, including overlapping copies, so edits cannot propagate
/// accidentally through the original dictionary.
///
/// Every token of the output lies inside one 0x4000-byte page, as in every stock stream:
/// when the next token would cross a page boundary, or leave a single byte no token can
/// fill, the rest of the page is filled with literal runs of the bytes that follow. An
/// unchanged stream whose tokens already keep to their pages comes back identical.
pub fn recompress(source: &[u8], replacement: &[u8]) -> Result<Vec<u8>> {
    let (_, original) = decompress(source)?;
    header_value(
        0,
        "replacement size",
        replacement.len() as u64,
        original.unpacked_size.into(),
    )?;
    let pieces = retained_pieces(source, original.packed_size as usize, replacement);
    let mut output = source[..20].to_vec();
    let mut index = 0;
    let mut pending = None;
    loop {
        let piece = match pending.take() {
            Some(piece) => piece,
            None => match pieces.get(index) {
                Some(&piece) => {
                    index += 1;
                    piece
                }
                None => break,
            },
        };
        let room = PAGE - output.len() % PAGE;
        let size = piece.size();
        let following = pieces.get(index).map(|next| next.size());
        if size <= room && (room - size != 1 || matches!(following, None | Some(1))) {
            push(&mut output, piece, replacement);
            continue;
        }
        // A single byte is left only before a one-byte token, which always fits it.
        assert!(room > 1, "method-4 page left with one byte");
        // Fill the page exactly with literal runs, then continue after the bytes they took.
        let mut start = piece.start;
        for count in literal_runs(room) {
            let count = count.min(replacement.len() - start);
            if count == 0 {
                break;
            }
            push(
                &mut output,
                Piece {
                    start,
                    count,
                    distance: None,
                },
                replacement,
            );
            start += count;
        }
        let mut rest = piece;
        loop {
            let end = rest.start + rest.count;
            if end > start {
                pending = Some(Piece {
                    start,
                    count: end - start,
                    distance: rest.distance,
                });
                break;
            }
            match pieces.get(index) {
                Some(&next) => {
                    rest = next;
                    index += 1;
                }
                None => break,
            }
        }
    }
    let packed = u32::try_from(output.len()).map_err(|_| Error::Overflow {
        offset: 0,
        size: output.len() as u64,
    })?;
    output[4..8].copy_from_slice(&packed.to_le_bytes());
    output[8..12].copy_from_slice(&packed.div_ceil(PAGE as u32).to_le_bytes());
    Ok(output)
}

/// The original tokens as pieces of the replacement, with each match that no longer
/// produces the replacement turned into a literal run.
fn retained_pieces(source: &[u8], packed: usize, replacement: &[u8]) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut cursor = 20;
    let mut written = 0;
    while cursor < packed {
        let token = source[cursor];
        cursor += 1;
        let piece = if token < 128 {
            let count = token as usize;
            cursor += count;
            Piece {
                start: written,
                count,
                distance: None,
            }
        } else {
            let second = source[cursor];
            cursor += 1;
            let count = (second & 15) as usize;
            let distance = ((token as usize & 127) << 4) | (second as usize >> 4);
            let kept =
                (0..count).all(|n| replacement[written + n] == replacement[written + n - distance]);
            Piece {
                start: written,
                count,
                distance: kept.then_some(distance),
            }
        };
        written += piece.count;
        pieces.push(piece);
    }
    pieces
}

fn push(output: &mut Vec<u8>, piece: Piece, replacement: &[u8]) {
    match piece.distance {
        None => {
            output.push(piece.count as u8);
            output.extend_from_slice(&replacement[piece.start..piece.start + piece.count]);
        }
        Some(distance) => output.extend_from_slice(&[
            0x80 | (distance >> 4) as u8,
            ((distance & 15) << 4) as u8 | piece.count as u8,
        ]),
    }
}

/// Literal run lengths, each 1 to 127, whose tokens fill exactly `room` encoded bytes
/// (at least two: a literal token carries at least one byte).
pub(crate) fn literal_runs(mut room: usize) -> Vec<usize> {
    let mut runs = Vec::new();
    while room > 0 {
        let count = match room {
            // 127 bytes would leave one byte; 126 leaves two, a one-byte run.
            129 => LONGEST_LITERAL - 1,
            room if room > LONGEST_LITERAL + 1 => LONGEST_LITERAL,
            room => room - 1,
        };
        runs.push(count);
        room -= count + 1;
    }
    runs
}
