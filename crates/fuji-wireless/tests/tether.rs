use fujimod_fuji_wireless::tether::*;
use std::net::Ipv4Addr;
#[test]
fn broadcast_uses_explicit_interface() {
    assert_eq!(
        discovery(Ipv4Addr::new(192, 0, 2, 5)),
        b"DISCOVERY * HTTP/1.1\r\nHOST: 192.0.2.5\r\nMX: 5\r\nSERVICE: PCSS/1.0\r\n"
    );
    assert_eq!(DISCOVERY_PORT, 51562);
    assert_eq!(INVITE_PORT, 51560);
}
#[test]
fn invitation_preserves_camera_name() {
    let invite=Invitation::parse(b"NOTIFY * HTTP/1.1\r\nDSC: 192.0.2.10\r\nDSCPORT: 55740\r\nCAMERANAME: Camera With Spaces\r\n").unwrap();
    assert_eq!(invite.camera.port(), 55740);
    assert_eq!(invite.name, "Camera With Spaces");
}
#[test]
fn malformed_invitations_refused() {
    for bytes in [
        b"DSC: 1.2.3.4\r\n".as_slice(),
        b"DSC: 1.2.3.4\r\nDSCPORT: 0\r\nCAMERANAME: X\r\n",
        b"DSC: 1.2.3.4\r\nDSC: 1.2.3.5\r\nDSCPORT: 5\r\nCAMERANAME: X\r\n",
        b"DSC: 1.2.3.4\r\nDSCPORT: 5\r\nCAMERANAME: X",
    ] {
        assert!(Invitation::parse(bytes).is_err());
    }
}

const SDK_INVITE: &[u8] = b"NOTIFY * HTTP/1.1\r\nDSC: 192.0.2.12\r\nCAMERANAME: FUJIFILM GFX100RF\r\nDSCPORT: 55740\r\nMX: 5\r\nSERVICE: PCSS/1.0\r\n";

#[test]
fn sdk_beacon_is_nul_terminated_without_changing_legacy() {
    let address = Ipv4Addr::new(192, 0, 2, 5);
    let mut expected = discovery(address);
    expected.push(0);
    assert_eq!(
        discovery_with_profile(address, DiscoveryProfile::Sdk),
        expected
    );
    assert_eq!(
        discovery_with_profile(address, DiscoveryProfile::AdvertisedPort),
        discovery(address)
    );
}
#[test]
fn sdk_endpoint_policy_does_not_guess_from_advertised_port() {
    let sdk = Invitation::parse_with_profile(SDK_INVITE, DiscoveryProfile::Sdk).unwrap();
    assert_eq!(sdk.camera.port(), SDK_COMMAND_PORT);
    assert_eq!(sdk.camera.ip(), &Ipv4Addr::new(192, 0, 2, 12));
    let legacy = Invitation::parse(SDK_INVITE).unwrap();
    assert_eq!(legacy.camera.port(), 55740);
    let no_port = String::from_utf8(SDK_INVITE.to_vec())
        .unwrap()
        .replace("DSCPORT: 55740", "OTHER: ignored");
    assert_eq!(
        Invitation::parse_with_profile(no_port.as_bytes(), DiscoveryProfile::Sdk)
            .unwrap()
            .camera
            .port(),
        15740
    );
    assert!(Invitation::parse(no_port.as_bytes()).is_err());
}
#[test]
fn sdk_rejects_wrong_service_and_malformed_order() {
    for (before, after) in [
        ("NOTIFY * HTTP/1.1", "IMPORT * HTTP/1.1"),
        ("MX: 5", "MX: 3"),
        ("PCSS/1.0", "PCAUTOSAVE/1.0"),
        ("DSC: 192.0.2.12", "DSC: hostname"),
        ("CAMERANAME: FUJIFILM GFX100RF", "CAMERANAME: "),
    ] {
        let bytes = String::from_utf8(SDK_INVITE.to_vec())
            .unwrap()
            .replace(before, after);
        assert!(
            Invitation::parse_with_profile(bytes.as_bytes(), DiscoveryProfile::Sdk).is_err(),
            "{before}"
        );
    }
    let mut terminated = SDK_INVITE.to_vec();
    terminated.push(0);
    assert!(Invitation::parse_with_profile(&terminated, DiscoveryProfile::Sdk).is_ok());
    terminated.push(0);
    assert!(Invitation::parse_with_profile(&terminated, DiscoveryProfile::Sdk).is_err());
}
#[test]
fn discovery_plan_uses_actual_subnet_not_a_fixed_slash_24() {
    let plan = DiscoveryPlan::new(
        Ipv4Addr::new(172, 20, 17, 9),
        Ipv4Addr::new(255, 255, 240, 0),
        DiscoveryProfile::Sdk,
    )
    .unwrap();
    assert_eq!(*plan.broadcast.ip(), Ipv4Addr::new(172, 20, 31, 255));
    assert_eq!(plan.broadcast.port(), 51562);
    assert_eq!(plan.listen.port(), 51560);
    assert_eq!(*plan.listen.ip(), Ipv4Addr::new(172, 20, 17, 9));
    assert_eq!(plan.beacon().last(), Some(&0));
    assert_eq!(
        subnet_broadcast(
            Ipv4Addr::new(192, 0, 2, 4),
            Ipv4Addr::new(255, 255, 255, 252)
        )
        .unwrap(),
        Ipv4Addr::new(192, 0, 2, 7)
    );
    for mask in [
        [0, 0, 0, 0],
        [255, 255, 255, 255],
        [255, 255, 255, 254],
        [255, 0, 255, 0],
    ] {
        assert!(subnet_broadcast(Ipv4Addr::new(192, 0, 2, 1), mask.into()).is_err());
    }
}

struct Duplex {
    input: std::collections::VecDeque<u8>,
    output: Vec<u8>,
}
impl futures_lite::io::AsyncRead for Duplex {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        out: &mut [u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        if out.is_empty() {
            return std::task::Poll::Ready(Ok(0));
        }
        match self.input.pop_front() {
            Some(b) => {
                out[0] = b;
                std::task::Poll::Ready(Ok(1))
            }
            None => std::task::Poll::Ready(Ok(0)),
        }
    }
}
impl futures_lite::io::AsyncWrite for Duplex {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        bytes: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let count = bytes.len().min(2);
        self.output.extend(&bytes[..count]);
        std::task::Poll::Ready(Ok(count))
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}
#[test]
fn fragmented_sdk_accept_waits_for_service_before_answering() {
    futures_lite::future::block_on(async {
        let mut stream = Duplex {
            input: SDK_INVITE.iter().copied().collect(),
            output: vec![],
        };
        let invite = accept_with_profile(&mut stream, DiscoveryProfile::Sdk)
            .await
            .unwrap();
        assert_eq!(invite.camera.port(), 15740);
        assert!(stream.input.is_empty());
        assert_eq!(stream.output, b"HTTP/1.1 200 OK\r\n\0");
    });
}
#[test]
fn invalid_sdk_invitation_is_not_acknowledged() {
    futures_lite::future::block_on(async {
        let invalid = String::from_utf8(SDK_INVITE.to_vec())
            .unwrap()
            .replace("PCSS/1.0", "PCAUTOSAVE/1.0");
        let mut stream = Duplex {
            input: invalid.bytes().collect(),
            output: vec![],
        };
        assert!(
            accept_with_profile(&mut stream, DiscoveryProfile::Sdk)
                .await
                .is_err()
        );
        assert!(stream.output.is_empty());
    });
}
#[test]
fn sdk_fourth_line_can_be_empty() {
    futures_lite::future::block_on(async {
        let input = String::from_utf8(SDK_INVITE.to_vec())
            .unwrap()
            .replace("DSCPORT: 55740", "");
        let mut stream = Duplex {
            input: input.bytes().collect(),
            output: vec![],
        };
        assert!(
            accept_with_profile(&mut stream, DiscoveryProfile::Sdk)
                .await
                .is_ok()
        );
    });
}
