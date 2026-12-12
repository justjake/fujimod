use fujimod_fuji_wireless::{Error, gallery::*};
use fujimod_ptp::*;
use futures_lite::{future::block_on, io::AsyncRead};
use std::collections::VecDeque;
struct Peer {
    replies: VecDeque<Container<Vec<u8>>>,
    calls: Vec<(u16, Vec<u32>)>,
    changed: bool,
    changed_size: bool,
    refuse: bool,
}
impl Transport for Peer {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if c.kind == ContainerKind::Data {
            return Ok(());
        }
        let params: Vec<_> = c
            .payload
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        self.calls.push((c.code, params.clone()));
        let data = match c.code {
            GET_OBJECT_INFO => {
                let h = params[0];
                let date = match h {
                    1 => "20240101T120000",
                    2 => "20260101T120000",
                    _ => "bad",
                };
                ObjectInfo {
                    size: if self.changed_size
                        && self
                            .calls
                            .iter()
                            .filter(|(op, _)| *op == GET_OBJECT_INFO)
                            .count()
                            > 1
                    {
                        7
                    } else {
                        6
                    },
                    filename: if self.changed
                        && self
                            .calls
                            .iter()
                            .filter(|(op, _)| *op == GET_OBJECT_INFO)
                            .count()
                            > 1
                    {
                        "changed.MOV".into()
                    } else {
                        format!("{h}.MOV")
                    },
                    capture_date: date.into(),
                    ..Default::default()
                }
                .encode()
                .unwrap()
            }
            GET_DEVICE_PROP_VALUE => match params[0] {
                0xd222 => 3u32.to_le_bytes().to_vec(),
                0xd620 => 1u32.to_le_bytes().to_vec(),
                0xd621 => vec![1, 0, 0, 0, 1, 0, 0, 0],
                0xd212 => 0u16.to_le_bytes().to_vec(),
                _ => panic!("unknown property"),
            },
            GET_OBJECT_PROP_VALUE => vec![],
            GET_THUMB | GET_PREVIEW_THUMB => b"jpeg".to_vec(),
            SET_DEVICE_PROP_VALUE => vec![],
            _ => panic!("unexpected op {:#x}", c.code),
        };
        let refusal = self.refuse
            || c.code == GET_OBJECT_PROP_VALUE
            || (c.code == SET_DEVICE_PROP_VALUE && params.first() == Some(&0xd244));
        if !data.is_empty() && !refusal {
            self.replies.push_back(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: data,
            });
        }
        self.replies.push_back(Container {
            kind: ContainerKind::Response,
            code: if refusal {
                OPERATION_NOT_SUPPORTED
            } else {
                RESPONSE_OK
            },
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
impl StreamingTransport for Peer {
    async fn receive_into<S: ChunkSink>(&mut self, s: &mut S) -> fujimod_ptp::Result<()> {
        let c = self.replies.pop_front().unwrap();
        s.begin(Container {
            kind: c.kind,
            code: c.code,
            transaction: c.transaction,
            payload: c.payload.len(),
        })?;
        if !c.payload.is_empty() {
            s.write(&c.payload)?;
        }
        Ok(())
    }
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        _: ContainerKind,
        _: u16,
        _: u32,
        _: u32,
        _: &mut R,
    ) -> fujimod_ptp::Result<()> {
        panic!()
    }
}
fn session() -> Session<Peer> {
    Session::attached(
        Peer {
            replies: VecDeque::new(),
            calls: vec![],
            changed: false,
            changed_size: false,
            refuse: false,
        },
        1,
    )
}
fn gallery(profile: Profile) -> Gallery {
    Gallery {
        profile,
        sd_card_slot: SdCardSlot::Single,
        handles: vec![1, 2, 3],
        import: None,
    }
}
fn limits() -> CatalogLimits {
    CatalogLimits {
        max_objects: 3,
        max_page: 2,
        max_thumbnail_bytes: 4,
    }
}
#[test]
fn lazy_pages_newest_is_sorted_only_over_known_dates() {
    block_on(async {
        let mut s = session();
        let mut g = gallery(Profile::Legacy);
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        let p = c.load_page(0, 2, || false).await.unwrap();
        assert_eq!(p.loaded, 2);
        assert!(!p.complete);
        c.load_page(0, 2, || false).await.unwrap();
        let p = c.cached_page(0, 2, CatalogOrder::Newest).unwrap();
        assert_eq!(p.entries[0].metadata.handle, 2);
        c.load_page(2, 1, || false).await.unwrap();
        assert!(c.cached_page(0, 2, CatalogOrder::Newest).unwrap().complete);
        assert_eq!(
            c.cached_page(2, 1, CatalogOrder::Newest).unwrap().entries[0]
                .metadata
                .handle,
            3
        );
        assert_eq!(c.entry_at(1).unwrap().unwrap().metadata.handle, 2);
        assert!(c.load_page(0, 3, || false).await.is_err());
        drop(c);
        let peer = s.into_inner();
        assert_eq!(
            peer.calls
                .iter()
                .filter(|(op, _)| *op == GET_OBJECT_INFO)
                .count(),
            3
        );
        assert!(!peer.calls.iter().any(|(op, _)| *op == GET_THUMB));
    });
}
#[test]
fn explicit_thumbnail_selection_refresh_and_stale_tokens() {
    block_on(async {
        let mut s = session();
        let mut g = gallery(Profile::Legacy);
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        let e = c.load_page(0, 1, || false).await.unwrap().entries.remove(0);
        assert_eq!(c.thumbnail(&e, || false).await.unwrap(), b"jpeg");
        let item = c.select(&e, || false).await.unwrap();
        assert_eq!(item.handle, 1);
        assert_eq!(item.expected.filename, "1.MOV");
        c.refresh(|| false).await.unwrap();
        assert!(c.entry_by_handle(1).unwrap().is_none());
        assert!(c.select(&e, || false).await.is_err());
        assert_eq!(c.gallery().handles, [1, 2, 3]);
    });
}
#[test]
fn cancellation_and_xapp_fallback_persist_for_catalog_lifetime() {
    block_on(async {
        let mut s = session();
        let mut g = gallery(Profile::XApp);
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        assert!(matches!(
            c.load_page(0, 1, || true).await,
            Err(Error::Canceled)
        ));
        c.load_page(0, 1, || false).await.unwrap();
        assert!(!c.uses_object_properties());
        c.load_page(1, 1, || false).await.unwrap();
        drop(c);
        assert_eq!(
            s.into_inner()
                .calls
                .iter()
                .filter(|(op, _)| *op == GET_OBJECT_PROP_VALUE)
                .count(),
            1
        );
    });
}
#[test]
fn thumbnail_cap_and_metadata_errors_invalidate_snapshot() {
    block_on(async {
        let mut s = session();
        let mut g = gallery(Profile::Legacy);
        let mut l = limits();
        l.max_thumbnail_bytes = 3;
        let mut c = Catalog::new(&mut s, &mut g, l).unwrap();
        let e = c.load_page(0, 1, || false).await.unwrap().entries.remove(0);
        assert!(c.thumbnail(&e, || false).await.is_err());
        assert!(c.cached_page(0, 1, CatalogOrder::Camera).is_err());
        let mut s = Session::attached(
            Peer {
                replies: VecDeque::new(),
                calls: vec![],
                changed: false,
                changed_size: false,
                refuse: true,
            },
            1,
        );
        let mut g = gallery(Profile::Legacy);
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        assert!(c.load_page(0, 1, || false).await.is_err());
        assert!(c.entry_by_handle(1).is_err());
    });
}

#[test]
fn changed_handles_and_failed_slot_switch_invalidate_entries() {
    block_on(async {
        let mut s = Session::attached(
            Peer {
                replies: VecDeque::new(),
                calls: vec![],
                changed: true,
                changed_size: false,
                refuse: false,
            },
            1,
        );
        let mut g = gallery(Profile::Legacy);
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        let e = c.load_page(0, 1, || false).await.unwrap().entries.remove(0);
        assert!(c.select(&e, || false).await.is_err());
        assert!(c.entry_at(0).is_err());
        let mut s = session();
        let mut g = gallery(Profile::XApp);
        g.sd_card_slot = SdCardSlot::One;
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        let e = c.load_page(0, 1, || false).await.unwrap().entries.remove(0);
        assert!(c.switch_sd_card(SdCardSlot::Two, || false).await.is_err());
        assert!(c.select(&e, || false).await.is_err());
        drop(c);
        assert!(g.handles.is_empty());
    });
}

#[test]
fn thumbnail_checks_unchanged_representation_size() {
    block_on(async {
        let mut s = Session::attached(
            Peer {
                replies: VecDeque::new(),
                calls: vec![],
                changed: false,
                changed_size: true,
                refuse: false,
            },
            1,
        );
        let mut g = gallery(Profile::Legacy);
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        let e = c.load_page(0, 1, || false).await.unwrap().entries.remove(0);
        assert!(c.thumbnail(&e, || false).await.is_err());
        drop(c);
        assert!(!s.into_inner().calls.iter().any(|(op, _)| *op == GET_THUMB));
    });
}

#[test]
fn applying_a_filter_expires_entries_and_refresh_never_broadens_a_filtered_list() {
    block_on(async {
        let mut s = session();
        let mut g = gallery(Profile::XApp);
        g.import = Some(ImportMetadata {
            require_filtered_handles: false,
            filter_properties: vec![
                1, 0, 0, 0, 20, 0, 0, 0, 3, 0xd6, 4, 0, 1, 0, 0, 0, 0, 1, 0, 0, 63, 0, 1, 0,
            ],
            dates: vec![],
        });
        let mut c = Catalog::new(&mut s, &mut g, limits()).unwrap();
        let old = c.load_page(0, 1, || false).await.unwrap().entries.remove(0);
        let filter = TypedFilter::StarRatings(StarRatings::new([5]).unwrap());
        assert!(matches!(
            c.apply_filter(filter, || true).await,
            Err(Error::Canceled)
        ));
        let date = DateRange::new(FilterDate::new(2026, 1, 1).unwrap(), None).unwrap();
        assert!(
            c.apply_filter(TypedFilter::DateRange(date), || false)
                .await
                .is_err()
        );
        assert_eq!(c.gallery().handles, [1, 2, 3]);
        assert!(c.entry_by_handle(1).unwrap().is_some());
        c.apply_filter(filter, || false).await.unwrap();
        assert_eq!(c.gallery().handles, [1]);
        assert!(c.entry_by_handle(1).unwrap().is_none());
        assert!(c.select(&old, || false).await.is_err());
        let (_, g) = c.into_parts();
        assert!(g.import.as_ref().unwrap().require_filtered_handles);
        let mut peer = s.into_inner();
        peer.refuse = true;
        let mut s = Session::attached(peer, 100);
        let mut c = Catalog::new(&mut s, g, limits()).unwrap();
        assert!(
            c.refresh(|| false)
                .await
                .unwrap_err()
                .to_string()
                .contains("unfiltered")
        );
        assert!(c.gallery().handles.is_empty());
        assert!(
            !s.into_inner()
                .calls
                .iter()
                .any(|(op, _)| *op == GET_OBJECT_HANDLES)
        );
    });
}
