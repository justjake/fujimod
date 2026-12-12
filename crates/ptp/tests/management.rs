use fujimod_ptp::*;
use futures_lite::future::block_on;
use std::collections::VecDeque;
struct Step {
    op: u16,
    params: Vec<u32>,
    send: Option<Vec<u8>>,
    data: Option<Vec<u8>>,
    reply: Vec<u32>,
}
struct Host(VecDeque<Step>);
impl TransactionHandler for Host {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        let step = self.0.pop_front().expect("unexpected PTP operation");
        assert_eq!(c.code, step.op);
        assert_eq!(c.payload, words(&step.params));
        assert_eq!(data, step.send);
        let mut out = Vec::new();
        if let Some(payload) = step.data {
            out.push(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload,
            });
        }
        out.push(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: c.transaction,
            payload: words(&step.reply),
        });
        Ok(out)
    }
}
fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|n| n.to_le_bytes()).collect()
}
fn session(steps: Vec<Step>) -> Session<ManagedTransport<Host>> {
    Session::attached(ManagedTransport::new(Host(steps.into())), 1)
}
fn info() -> DeviceInfo {
    DeviceInfo {
        operations: vec![
            COPY_OBJECT,
            MOVE_OBJECT,
            RESET_DEVICE_PROP_VALUE,
            SET_OBJECT_REFERENCES,
        ],
        properties: vec![0x5001],
        ..Default::default()
    }
}
fn prop() -> Property {
    Property {
        code: 0x5001,
        data_type: DataType::U8,
        writable: true,
        default: Value::U8(0),
        current: Value::U8(1),
        form: PropertyForm::Any,
    }
}
#[test]
fn operation_shapes_and_copy_handle_and_ordered_references() {
    block_on(async {
        let mut s = session(vec![
            Step {
                op: GET_NUM_OBJECTS,
                params: vec![u32::MAX, 0, u32::MAX],
                send: None,
                data: None,
                reply: vec![12],
            },
            Step {
                op: COPY_OBJECT,
                params: vec![7, 0x10001, 0],
                send: None,
                data: None,
                reply: vec![99],
            },
            Step {
                op: MOVE_OBJECT,
                params: vec![7, 0x10001, 8],
                send: None,
                data: None,
                reply: vec![],
            },
            Step {
                op: RESET_DEVICE_PROP_VALUE,
                params: vec![0x5001],
                send: None,
                data: None,
                reply: vec![],
            },
            Step {
                op: GET_OBJECT_REFERENCES,
                params: vec![7],
                send: None,
                data: Some(words(&[2, 9, 8])),
                reply: vec![],
            },
            Step {
                op: SET_OBJECT_REFERENCES,
                params: vec![7],
                send: Some(words(&[2, 8, 9])),
                data: None,
                reply: vec![],
            },
            Step {
                op: SET_OBJECT_REFERENCES,
                params: vec![7],
                send: Some(words(&[0])),
                data: None,
                reply: vec![],
            },
        ]);
        assert_eq!(s.num_objects(u32::MAX, 0, u32::MAX).await.unwrap(), 12);
        assert_eq!(s.copy_object(&info(), 7, 0x10001, 0).await.unwrap(), 99);
        s.move_object(&info(), 7, 0x10001, 8).await.unwrap();
        s.reset_property(&info(), &prop()).await.unwrap();
        assert_eq!(s.object_references(7).await.unwrap(), [9, 8]);
        s.set_object_references(&info(), 7, &[8, 9]).await.unwrap();
        s.set_object_references(&info(), 7, &[]).await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn invalid_inputs_and_missing_advertisements_never_issue_commands() {
    block_on(async {
        let mut s = session(vec![]);
        for handle in [0, u32::MAX] {
            assert!(s.copy_object(&info(), handle, 0x10001, 0).await.is_err());
            assert!(s.object_references(handle).await.is_err());
            assert!(
                s.set_object_references(&info(), 7, &[handle])
                    .await
                    .is_err()
            );
        }
        for storage in [0, u32::MAX, 0x10000] {
            assert!(s.move_object(&info(), 7, storage, 0).await.is_err());
        }
        for parent in [7, u32::MAX] {
            assert!(s.copy_object(&info(), 7, 0x10001, parent).await.is_err());
        }
        assert!(
            s.copy_object(&DeviceInfo::default(), 7, 0x10001, 0)
                .await
                .is_err()
        );
        assert!(
            s.move_object(&DeviceInfo::default(), 7, 0x10001, 0)
                .await
                .is_err()
        );
        assert!(
            s.set_object_references(&DeviceInfo::default(), 7, &[])
                .await
                .is_err()
        );
        for code in [0, u16::MAX, 0x5002] {
            let mut p = prop();
            p.code = code;
            assert!(s.reset_property(&info(), &p).await.is_err());
        }
        let mut p = prop();
        p.writable = false;
        assert!(s.reset_property(&info(), &p).await.is_err());
        assert!(
            s.reset_property(&DeviceInfo::default(), &prop())
                .await
                .is_err()
        );
    });
}
#[test]
fn malformed_responses_do_not_become_success() {
    block_on(async {
        for reply in [vec![], vec![0], vec![u32::MAX], vec![7], vec![99, 100]] {
            let mut s = session(vec![Step {
                op: COPY_OBJECT,
                params: vec![7, 0x10001, 0],
                send: None,
                data: None,
                reply,
            }]);
            assert!(s.copy_object(&info(), 7, 0x10001, 0).await.is_err());
        }
        for data in [
            vec![],
            words(&[2, 8]),
            words(&[1, 0]),
            words(&[0, 99]),
            words(&[1, u32::MAX]),
        ] {
            let mut s = session(vec![Step {
                op: GET_OBJECT_REFERENCES,
                params: vec![7],
                send: None,
                data: Some(data),
                reply: vec![],
            }]);
            assert!(s.object_references(7).await.is_err());
        }
        let mut s = session(vec![Step {
            op: GET_NUM_OBJECTS,
            params: vec![0x10001, 0, 0],
            send: None,
            data: Some(vec![1]),
            reply: vec![2],
        }]);
        assert!(s.num_objects(0x10001, 0, 0).await.is_err());
    });
}
