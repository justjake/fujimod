//! Explicit gallery selections; no inferred camera-offered queue protocol.
use super::{
    CAMERA_STATE, Destination, Error, Gallery, Inspection, ObjectInfo, Profile, Progress, Result,
    Session, Transport, download_checked, events, finish_download, with_cleanup,
};
use crate::remote_session::bounded;
use std::{collections::BTreeSet, time::Duration};

/// Original identity captured during browsing, before this batch starts.
#[derive(Debug, Clone)]
pub struct BatchItem {
    pub handle: u32,
    pub expected: ObjectInfo,
}
impl From<&Inspection> for BatchItem {
    fn from(inspection: &Inspection) -> Self {
        Self {
            handle: inspection.handle(),
            expected: inspection.info().clone(),
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct BatchLimits {
    pub max_items: usize,
    pub max_object_bytes: u32,
    pub max_total_bytes: u64,
    /// Bounds each item's state check, transfer and ordinary cleanup together.
    pub item_timeout: Duration,
    /// Separate cleanup budget after an item deadline expires.
    pub cleanup_timeout: Duration,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BatchProgress {
    pub total: u32,
    pub completed: u32,
    pub saved: u32,
    pub skipped: u32,
    /// Original bytes accounted for, including validated resumes and receipts.
    pub bytes: u64,
    pub total_bytes: u64,
    pub current: Progress,
}
/// Explicit selection from an already-open gallery on this same camera.
pub struct BatchSelection<'a> {
    pub gallery: &'a Gallery,
    pub items: &'a [BatchItem],
    pub camera: &'a str,
}

/// Sequential, bounded original downloads with receipt-based interruption
/// recovery. Recheck DF00 access and original identity before each item. A
/// changed handle is rejected before consulting receipts or resuming data.
/// The callback may cancel between transactions; in-flight I/O is bounded by
/// item_timeout. Retry on a fresh session/gallery after a transport failure.
pub async fn download_batch<T: Transport>(
    s: &mut Session<T>,
    selection: BatchSelection<'_>,
    destination: &mut impl Destination,
    limits: BatchLimits,
    mut notify: impl FnMut(BatchProgress) -> bool,
) -> Result<BatchProgress> {
    let BatchSelection {
        gallery,
        items,
        camera,
    } = selection;
    if limits.max_items == 0
        || limits.max_object_bytes == 0
        || limits.max_total_bytes == 0
        || limits.item_timeout.is_zero()
        || limits.cleanup_timeout.is_zero()
        || items.len() > limits.max_items
        || items.len() > u32::MAX as usize
    {
        return Err(Error::Protocol("invalid gallery batch limits".into()));
    }
    let available: BTreeSet<_> = gallery.handles.iter().copied().collect();
    let mut selected = BTreeSet::new();
    let mut status = BatchProgress {
        total: items.len() as u32,
        ..Default::default()
    };
    for item in items {
        if item.handle == 0
            || item.handle == u32::MAX
            || !available.contains(&item.handle)
            || !selected.insert(item.handle)
            || matches!(item.expected.size, 0 | u32::MAX)
            || item.expected.size > limits.max_object_bytes
        {
            return Err(Error::Protocol(
                "invalid or oversized gallery batch item".into(),
            ));
        }
        status.total_bytes = status
            .total_bytes
            .checked_add(u64::from(item.expected.size))
            .ok_or_else(|| Error::Protocol("gallery batch byte overflow".into()))?;
    }
    if status.total_bytes > limits.max_total_bytes {
        return Err(Error::Protocol("gallery batch exceeds byte limit".into()));
    }
    for item in items {
        status.current = Progress {
            size: item.expected.size,
            ..Default::default()
        };
        if !notify(status) {
            return Err(Error::Canceled);
        }
        let previous_bytes = status.bytes;
        let mut prepared = false;
        let result = bounded(
            limits.item_timeout,
            futures_lite::future::pending(),
            async {
                // D212 contains changes, not a full state snapshot. An empty
                // poll keeps the gallery's previous access grant in effect.
                let changes = events(s).await?;
                if let Some((_, state)) = changes
                    .into_iter()
                    .rev()
                    .find(|(code, _)| *code == CAMERA_STATE)
                {
                    let accessible = match gallery.profile {
                        Profile::Legacy => state == 2,
                        Profile::LegacyRemote => matches!(state, 6 | 11),
                        Profile::XApp => matches!(state, 6 | 20),
                    };
                    if !accessible {
                        return Err(Error::Protocol("camera left gallery access state".into()));
                    }
                }
                prepared = true;
                download_checked(
                    s,
                    gallery.profile,
                    item.handle,
                    Some(&item.expected),
                    camera,
                    destination,
                    |current| {
                        status.current = current;
                        status.bytes = previous_bytes + u64::from(current.bytes);
                        notify(status)
                    },
                )
                .await
            },
        )
        .await;
        let result = if matches!(result, Err(Error::Timeout(_))) && prepared {
            let cleanup = bounded(
                limits.cleanup_timeout,
                futures_lite::future::pending(),
                finish_download(s, gallery.profile),
            )
            .await;
            with_cleanup(result, cleanup)
        } else {
            result
        };
        let progress = result?;
        status.current = progress;
        status.completed += 1;
        if progress.total == 0 {
            status.skipped += 1;
        } else {
            status.saved += progress.saved;
        }
        status.bytes = previous_bytes + u64::from(item.expected.size);
        if !notify(status) && status.completed < status.total {
            return Err(Error::Canceled);
        }
    }
    Ok(status)
}
