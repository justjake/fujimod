use fujimod_ptp::*;
use futures_lite::future::block_on;

type Request = (Vec<u8>, Option<Vec<u8>>, usize);
#[derive(Default)]
struct Host {
    replies: std::collections::VecDeque<PacketReply>,
    requests: Vec<Request>,
}
impl PacketHandler for Host {
    async fn submit(
        &mut self,
        cmd: Vec<u8>,
        out: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<PacketReply> {
        self.requests.push((cmd, out, limit));
        self.replies.pop_front().ok_or(Error::Ended)
    }
}
fn response(id: u8, data: Option<Vec<u8>>) -> PacketReply {
    PacketReply {
        data,
        response: vec![12, 0, 0, 0, 3, 0, 1, 0x20, id, 0, 0, 0],
    }
}
fn attach(
    replies: impl IntoIterator<Item = PacketReply>,
) -> Session<ManagedTransport<HostPackets<Host>>> {
    let host = Host {
        replies: replies.into_iter().collect(),
        ..Host::default()
    };
    Session::attached(ManagedTransport::new(HostPackets::new(host, 4, 2)), 7)
}
#[test]
fn separate_payloads_and_response_parameters() {
    block_on(async {
        let mut r = response(7, Some(vec![1, 2, 3, 4]));
        r.response[0] = 16;
        r.response.extend(99u32.to_le_bytes());
        let mut s = attach([r, response(8, None), response(9, Some(vec![]))]);
        let read = s
            .call(GET_DEVICE_PROP_VALUE, &[0x5001], None)
            .await
            .unwrap();
        assert_eq!(read.data, [1, 2, 3, 4]);
        assert_eq!(read.params, [99]);
        s.call(SET_DEVICE_PROP_VALUE, &[0x5002], Some(&[1, 2]))
            .await
            .unwrap();
        assert!(
            s.call(GET_OBJECT, &[3], None)
                .await
                .unwrap()
                .data
                .is_empty()
        );
        let h = s.into_inner().into_inner().into_inner();
        assert_eq!(h.requests.len(), 3);
        assert_eq!(
            h.requests[0],
            (
                vec![16, 0, 0, 0, 1, 0, 0x15, 0x10, 7, 0, 0, 0, 1, 0x50, 0, 0],
                None,
                4
            )
        );
        assert_eq!(
            h.requests[1],
            (
                vec![16, 0, 0, 0, 1, 0, 0x16, 0x10, 8, 0, 0, 0, 2, 0x50, 0, 0],
                Some(vec![1, 2]),
                0
            )
        );
    });
}
#[test]
fn require_an_exact_response_and_transaction() {
    block_on(async {
        for (index, value, length) in [
            (0, 0, 0),
            (0, 16, 12),
            (0, 12, 16),
            (0, 13, 13),
            (0, 36, 36),
            (4, 2, 12),
            (8, 6, 12),
        ] {
            let mut r = response(7, Some(vec![42]));
            r.response[index] = value;
            r.response.resize(length, 0);
            let mut s = attach([r]);
            for _ in 0..2 {
                assert!(matches!(
                    s.call(GET_OBJECT, &[1], None).await,
                    Err(Error::Protocol(_))
                ));
            }
            assert_eq!(s.into_inner().into_inner().into_inner().requests.len(), 1);
        }
    });
}
#[test]
fn limits_and_one_way_data() {
    block_on(async {
        for (out, data, submitted) in [
            (None, Some(vec![0; 5]), 1),
            (Some(vec![0; 3]), None, 0),
            (Some(vec![]), Some(vec![]), 1),
        ] {
            let mut s = attach([response(7, data)]);
            assert!(matches!(
                s.call(0x9010, &[], out.as_deref()).await,
                Err(Error::Protocol(_))
            ));
            assert_eq!(
                s.into_inner().into_inner().into_inner().requests.len(),
                submitted
            );
        }
    });
}
#[test]
fn only_a_complete_camera_error_allows_reuse() {
    block_on(async {
        let mut r = response(7, None);
        r.response[6] = 0x19;
        let mut s = attach([r, response(8, None)]);
        assert!(matches!(
            s.call(0x9010, &[], None).await,
            Err(Error::Response { code: 0x2019, .. })
        ));
        s.call(0x9010, &[], None).await.unwrap();
        assert!(matches!(s.call(0x9010, &[], None).await, Err(Error::Ended)));
        assert!(matches!(
            s.call(0x9010, &[], None).await,
            Err(Error::Protocol(_))
        ));
    });
}

#[test]
fn distinguish_new_and_reused_sessions_independently_of_transaction_numbers() {
    block_on(async {
        let mut reused = response(0, None);
        reused.response[6..8].copy_from_slice(&SESSION_ALREADY_OPEN.to_le_bytes());
        let session = Session::open(attach([reused]).into_inner()).await.unwrap();
        assert!(!session.is_unused());

        let mut fresh = Session::open_at(attach([response(6, None)]).into_inner(), 6)
            .await
            .unwrap();
        assert!(fresh.is_unused());
        assert_eq!(fresh.next_transaction(), 7);
        assert!(fresh.call(GET_DEVICE_INFO, &[], None).await.is_err());
        assert!(!fresh.is_unused());

        let mut attached = attach([response(7, None)]);
        assert!(attached.is_unused());
        attached.call(GET_DEVICE_INFO, &[], None).await.unwrap();
        assert!(!attached.is_unused());
    });
}
