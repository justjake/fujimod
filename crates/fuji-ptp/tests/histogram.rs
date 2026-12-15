use fujimod_fuji_ptp::histogram::*;
use fujimod_ptp::*;
use futures_lite::future::block_on;
fn payload() -> Vec<u8> {
    (0..1024u32).flat_map(u32::to_le_bytes).collect()
}
#[test]
fn exact_width_little_endian_and_channel_boundaries() {
    let bytes = payload();
    let h = Histogram::decode(&bytes).unwrap();
    for channel in 0..CHANNELS {
        for bin in 0..BINS {
            assert_eq!(h.channels()[channel][bin], (channel * BINS + bin) as u32);
        }
    }
    for len in 0..PAYLOAD_BYTES {
        assert!(Histogram::decode(&bytes[..len]).is_err());
    }
    let mut extra = bytes;
    extra.push(0);
    assert!(Histogram::decode(&extra).is_err());
    let d = h.diagnostics();
    assert!(!d.equal_totals);
    assert_eq!(d.channels[0].samples, 32640);
    assert_eq!(d.channels[0].highest_fraction, Some(255.0 / 32640.0));
}
#[test]
fn diagnostics_do_not_overflow_or_invent_empty_fractions() {
    let h = Histogram::decode(&vec![255; PAYLOAD_BYTES]).unwrap();
    let d = h.diagnostics();
    assert!(d.equal_totals);
    for c in d.channels {
        assert_eq!(c.samples, u64::from(u32::MAX) * 256);
        assert_eq!(c.highest_fraction, Some(1.0 / 256.0));
    }
    let empty = Histogram::decode(&vec![0; PAYLOAD_BYTES])
        .unwrap()
        .diagnostics();
    assert!(empty.equal_totals);
    assert!(
        empty
            .channels
            .iter()
            .all(|c| c.samples == 0 && c.highest_fraction.is_none() && c.lowest_fraction.is_none())
    );
}
struct Host {
    data: Vec<u8>,
    params: Vec<u8>,
    code: u16,
    calls: usize,
}
impl TransactionHandler for Host {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        self.calls += 1;
        assert_eq!(c.code, GET_DEVICE_PROP_VALUE);
        assert_eq!(c.payload, 0xd22fu32.to_le_bytes());
        assert!(data.is_none());
        let mut out = vec![];
        if self.code == RESPONSE_OK {
            out.push(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: self.data.clone(),
            });
        }
        out.push(Container {
            kind: ContainerKind::Response,
            code: self.code,
            transaction: c.transaction,
            payload: self.params.clone(),
        });
        Ok(out)
    }
}
#[test]
fn single_transaction_rejects_malformed_and_propagates_camera_failure() {
    block_on(async {
        for (data, params, code, success) in [
            (payload(), vec![], RESPONSE_OK, true),
            (vec![0; 4], vec![], RESPONSE_OK, false),
            (payload(), vec![0; 4], RESPONSE_OK, false),
            (vec![], vec![], DEVICE_PROP_NOT_SUPPORTED, false),
        ] {
            let mut s = Session::attached(
                ManagedTransport::new(Host {
                    data,
                    params,
                    code,
                    calls: 0,
                }),
                1,
            );
            let result = read(&mut s).await;
            assert_eq!(result.is_ok(), success);
            if code != RESPONSE_OK {
                assert!(matches!(
                    result,
                    Err(Error::Response {
                        code: DEVICE_PROP_NOT_SUPPORTED,
                        ..
                    })
                ));
            }
            assert_eq!(s.into_inner().into_inner().calls, 1);
        }
    });
}
