//! A share can export its own native owner or forward an existing USB owner.
use super::*;
use crate::connection::{Device, DeviceFilter, DiscoverySource};
use fujimod_usb_proxy::{Client, RemoteDevice};
use std::collections::{BTreeSet, HashMap};

type Controller = Arc<async_lock::Mutex<Option<Client>>>;
pub(super) enum Source {
    Native {
        owner: Arc<DeviceOwner>,
        exporter: Exporter,
    },
    Device {
        device: Arc<dyn super::SharedDevice>,
        claim: Mutex<Option<String>>,
    },
    Proxy {
        device: Box<RemoteDevice>,
        ready: Option<std::path::PathBuf>,
        clients: Mutex<HashMap<String, Controller>>,
        claimed: Mutex<BTreeSet<String>>,
    },
}
impl Source {
    pub fn native(owner: Arc<DeviceOwner>) -> Self {
        Self::Native {
            exporter: Exporter::new([owner.clone()]),
            owner,
        }
    }
    pub fn device(device: Arc<dyn super::SharedDevice>) -> Self {
        Self::Device {
            device,
            claim: Mutex::new(None),
        }
    }
    pub async fn proxy(
        source: &DiscoverySource,
        selector: Option<&str>,
        ready: Option<std::path::PathBuf>,
    ) -> crate::Result<Self> {
        let mut devices = crate::connection::discover(source, DeviceFilter::Fujifilm).await?;
        if let Some(selector) = selector {
            devices.retain(|device| {
                device.bus_id() == selector || device.serial_number() == Some(selector)
            });
        }
        if devices.len() != 1 {
            return Err(error("Expected one selected proxy camera"));
        }
        let Device::Proxy(device) = devices.remove(0) else {
            return Err(error("Expected proxy camera"));
        };
        Ok(Self::Proxy {
            device: Box::new(device),
            ready,
            clients: Mutex::new(HashMap::new()),
            claimed: Mutex::new(BTreeSet::new()),
        })
    }
    pub fn descriptor(&self) -> &fujimod_usb_proxy::Device {
        match self {
            Self::Native { owner, .. } => &owner.descriptor,
            Self::Device { device, .. } => device.descriptor(),
            Self::Proxy { device, .. } => &device.descriptor,
        }
    }
    pub fn present(&self) -> bool {
        match self {
            Self::Native { owner, .. } => owner.status().present,
            Self::Device { .. } => true,
            Self::Proxy { ready, .. } => ready.as_ref().is_none_or(|path| path.is_file()),
        }
    }
    pub fn fenced(&self) -> bool {
        match self {
            Self::Native { owner, .. } => owner.status().fenced,
            Self::Device { .. } | Self::Proxy { .. } => false,
        }
    }
    pub fn owns(&self, id: &str, device: &str) -> bool {
        match self {
            Self::Native { exporter, .. } => exporter.owns(id, device),
            Self::Device { claim, .. } => {
                self.descriptor().id == device && claim.lock().unwrap().as_deref() == Some(id)
            }
            Self::Proxy { claimed, .. } => {
                self.descriptor().id == device && claimed.lock().unwrap().contains(id)
            }
        }
    }
    pub fn abandon(&self, id: &str) -> bool {
        match self {
            Self::Native { exporter, .. } => exporter.abandon(id),
            Self::Device { claim, .. } => {
                let mut claim = claim.lock().unwrap();
                let held = claim.as_deref() == Some(id);
                if held {
                    *claim = None;
                }
                held
            }
            Self::Proxy {
                clients, claimed, ..
            } => {
                // Dropping an unclosed upstream controller lets that USB owner
                // fence its own session. Never send recovery or replay here.
                clients.lock().unwrap().remove(id);
                claimed.lock().unwrap().remove(id)
            }
        }
    }
    pub async fn execute(&self, id: &str, message: Message) -> Completion {
        let result: crate::Result<Completion> = async {
            match self {
                Self::Native { exporter, .. } => {
                    let raw = exporter.handle(id, &message.encode()?).await?;
                    match Message::decode(&raw)? {
                        Message::Result { completion, .. } => Ok(completion),
                        _ => Err(error("Invalid exporter reply")),
                    }
                }
                Self::Device { device, claim } => {
                    let Message::Execute { op, .. } = message else {
                        return Err(error("Expected USB execute message"));
                    };
                    let opening = matches!(op, Operation::Open { .. });
                    let closing = matches!(op, Operation::Close);
                    {
                        let holder = claim.lock().unwrap();
                        match (holder.as_deref(), opening) {
                            (Some(holder), _) if holder != id => {
                                return Err(error("Shared camera is in use"));
                            }
                            (None, false) => return Err(error("Shared camera is not claimed")),
                            _ => (),
                        }
                    }
                    let reply = device.execute(op).await;
                    if reply.error.is_none() {
                        if opening {
                            *claim.lock().unwrap() = Some(id.into());
                        }
                        if closing {
                            *claim.lock().unwrap() = None;
                        }
                    }
                    Ok(reply)
                }
                Self::Proxy {
                    device,
                    ready,
                    clients,
                    claimed,
                } => {
                    let Message::Execute {
                        device: target,
                        op,
                        timeout_ms,
                        ..
                    } = message
                    else {
                        return Err(error("Expected USB execute message"));
                    };
                    let slot = clients
                        .lock()
                        .unwrap()
                        .entry(id.into())
                        .or_insert_with(|| Arc::new(async_lock::Mutex::new(None)))
                        .clone();
                    let mut client = slot.lock().await;
                    if client.is_none() {
                        *client = Some(if let Some(path) = ready {
                            #[derive(serde::Deserialize)]
                            struct Endpoint {
                                url: String,
                                token: String,
                            }
                            let endpoint: Endpoint =
                                serde_json::from_slice(&std::fs::read(path).map_err(error)?)
                                    .map_err(error)?;
                            device.connect_via(&endpoint.url, &endpoint.token).await?
                        } else {
                            device.connect().await?
                        });
                    }
                    let opening = matches!(op, Operation::Open { .. });
                    let closing = matches!(op, Operation::Close);
                    let reply = client
                        .as_mut()
                        .unwrap()
                        .request(&target, op, Duration::from_millis(timeout_ms.into()))
                        .await?;
                    if reply.error.is_none() {
                        if opening {
                            claimed.lock().unwrap().insert(id.into());
                        }
                        if closing {
                            claimed.lock().unwrap().remove(id);
                            *client = None;
                        }
                    }
                    Ok(reply)
                }
            }
        }
        .await;
        result.unwrap_or_else(|failure| failed(failure.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_tungstenite::tungstenite::Message as Frame;

    async fn server(expected_token: &'static str) -> (String, Arc<Mutex<Vec<Operation>>>) {
        let listener = async_net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/usb-proxy/ws", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        std::thread::spawn(move || {
            futures_lite::future::block_on(async move {
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let calls = calls.clone();
                    std::thread::spawn(move || {
                        futures_lite::future::block_on(async move {
                            let mut socket = async_tungstenite::accept_async(stream).await.unwrap();
                            let mut pipeline = Pipeline::default();
                            while let Some(Ok(Frame::Binary(raw))) = socket.next().await {
                                let message = Message::decode(&raw).unwrap();
                                let reply = if let Message::Hello { token, reason, .. } = message {
                                    assert_eq!(token, expected_token);
                                    assert_eq!(reason.as_deref(), Some("forwarding test"));
                                    Some(Message::Ready {
                                        version: VERSION,
                                        id: "test".into(),
                                    })
                                } else {
                                    pipeline
                                        .handle(message, |message| async {
                                            let Message::Execute { op, .. } = message else {
                                                unreachable!()
                                            };
                                            calls.lock().unwrap().push(op.clone());
                                            if matches!(op, Operation::List) {
                                                Completion {
                                                    devices: vec![fujimod_usb_proxy::Device {
                                                        id: "camera".into(),
                                                        vendor_id: 0x04cb,
                                                        product_id: 0xff80,
                                                        manufacturer: None,
                                                        product: None,
                                                        serial: None,
                                                        interfaces: vec![],
                                                        status: None,
                                                    }],
                                                    ..Default::default()
                                                }
                                            } else {
                                                Completion::default()
                                            }
                                        })
                                        .await
                                        .unwrap()
                                };
                                if let Some(reply) = reply
                                    && socket
                                        .send(Frame::Binary(reply.encode().unwrap().into()))
                                        .await
                                        .is_err()
                                {
                                    break;
                                }
                            }
                        })
                    });
                }
            })
        });
        (url, observed)
    }
    fn message(op: Operation) -> Message {
        Message::Execute {
            seq: 1,
            device: "camera".into(),
            op,
            timeout_ms: 1000,
        }
    }
    #[test]
    fn proxy_share_forwards_sessions_and_reloads_the_agent_endpoint() {
        futures_lite::future::block_on(async {
            let (url, first) = server("test").await;
            let ready = std::env::temp_dir()
                .join(format!("fujimod-share-source-{}.json", std::process::id()));
            std::fs::write(
                &ready,
                serde_json::to_vec(&serde_json::json!({"url": url, "token": "test"})).unwrap(),
            )
            .unwrap();
            let source = Source::proxy(
                &DiscoverySource::Proxy {
                    url,
                    token: "test".into(),
                    reason: Some("forwarding test".into()),
                },
                Some("camera"),
                Some(ready.clone()),
            )
            .await
            .unwrap();
            let open = Operation::Open {
                configuration: 1,
                interface: 0,
                alternate: 0,
            };
            assert!(
                source
                    .execute("one", message(open.clone()))
                    .await
                    .error
                    .is_none()
            );
            assert!(source.owns("one", "camera"));
            assert!(
                source
                    .execute("one", message(Operation::Close))
                    .await
                    .error
                    .is_none()
            );
            assert!(!source.owns("one", "camera"));
            assert!(!source.abandon("one"));
            assert!(matches!(
                first.lock().unwrap().as_slice(),
                [Operation::List, Operation::Open { .. }, Operation::Close]
            ));
            let (next_url, second) = server("next").await;
            std::fs::write(
                &ready,
                serde_json::to_vec(&serde_json::json!({"url": next_url, "token": "next"})).unwrap(),
            )
            .unwrap();
            assert!(source.execute("two", message(open)).await.error.is_none());
            assert!(source.abandon("two"));
            assert!(!source.owns("two", "camera"));
            // An unclosed controller is dropped; no invented Close or recovery.
            assert!(matches!(
                second.lock().unwrap().as_slice(),
                [Operation::Open { .. }]
            ));
            std::fs::remove_file(&ready).unwrap();
            assert!(!source.present());
        });
    }
}
