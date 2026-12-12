//! Original USB storage transfers. No connection-mode changes or event reads.
use fujimod_fuji_wireless as wireless;
use fujimod_ptp as ptp;
use wireless::{
    gallery::{BatchItem, BatchLimits, BatchProgress},
    import::{Destination, Progress},
};

const CHUNK_BYTES: u32 = 1024 * 1024;

/// The parent validates selection bounds, camera key, limits and USB scope.
/// Transfer deadlines end before durable publication: `complete` is a commit
/// operation and must not be abandoned midway by an internal timeout.
pub(super) async fn download<T: ptp::StreamingTransport>(
    session: &mut ptp::Session<T>,
    camera: &str,
    items: &[BatchItem],
    destination: &mut impl Destination,
    limits: BatchLimits,
    mut notify: impl FnMut(BatchProgress) -> bool,
) -> wireless::Result<BatchProgress> {
    let mut status = BatchProgress {
        total: items.len() as u32,
        total_bytes: items.iter().map(|i| u64::from(i.expected.size)).sum(),
        ..Default::default()
    };
    for item in items {
        let previous_bytes = status.bytes;
        status.current = Progress {
            offered: 1,
            size: item.expected.size,
            ..Default::default()
        };
        if !notify(status) {
            return Err(wireless::Error::Canceled);
        }
        let photo = wireless::Photo::from(&item.expected);
        let saved =
            wireless::remote_session::bounded(limits.item_timeout, std::future::pending(), async {
                identity(session, item).await?;
                if destination.saved(camera, &photo) {
                    identity(session, item).await?;
                    return Ok(true);
                }
                status.current.total = 1;
                let mut offset = destination.resume(camera, &photo).await?;
                if offset > item.expected.size {
                    return Err(wireless::Error::Protocol(
                        "resume exceeds original size".into(),
                    ));
                }
                status.current.bytes = offset;
                status.bytes = previous_bytes + u64::from(offset);
                while offset < item.expected.size {
                    if !notify(status) {
                        return Err(wireless::Error::Canceled);
                    }
                    let length = CHUNK_BYTES.min(item.expected.size - offset);
                    let reply = session
                        .download_bounded(
                            ptp::GET_PARTIAL_OBJECT,
                            &[item.handle, offset, length],
                            length as usize,
                        )
                        .await?;
                    if reply.data.is_empty()
                        || reply.params.len() != 1
                        || reply.params[0] as usize != reply.data.len()
                    {
                        return Err(wireless::Error::Protocol(
                            "partial object byte count mismatch".into(),
                        ));
                    }
                    // Cancellation after I/O must not write an unwanted checkpoint.
                    if !notify(status) {
                        return Err(wireless::Error::Canceled);
                    }
                    destination.write(offset, &reply.data).await?;
                    offset += reply.data.len() as u32;
                    status.current.bytes = offset;
                    status.bytes = previous_bytes + u64::from(offset);
                }
                identity(session, item).await?;
                if !notify(status) {
                    return Err(wireless::Error::Canceled);
                }
                Ok(false)
            })
            .await?;
        if saved {
            status.skipped += 1;
        } else {
            destination.complete(camera, &photo).await?;
            status.saved += 1;
            status.current.saved = 1;
        }
        status.current.bytes = item.expected.size;
        status.bytes = previous_bytes + u64::from(item.expected.size);
        status.completed += 1;
        if !notify(status) && status.completed < status.total {
            return Err(wireless::Error::Canceled);
        }
    }
    Ok(status)
}
async fn identity<T: ptp::StreamingTransport>(
    session: &mut ptp::Session<T>,
    item: &BatchItem,
) -> wireless::Result<()> {
    if session.object_info(item.handle).await? != item.expected {
        return Err(wireless::Error::Protocol(
            "USB photo identity changed".into(),
        ));
    }
    Ok(())
}
