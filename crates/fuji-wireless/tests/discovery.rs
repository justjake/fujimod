use fujimod_fuji_wireless::discovery::{
    Discover, IMPORT_PORT, Purpose, REGISTER_PORT, Request, accepted, complete,
};
use std::net::Ipv4Addr;

/// X100T 1.11's DISCOVER for registration.
const REGISTER_DISCOVER: &[u8] = b"DISCOVER * HTTP/1.1\r\nMX:3\r\nHOST:192.168.4.255:$\r\nDSCADDR:192.168.4.100\r\nSERVICE:PCAUTOSAVE/1.0\r\n";

#[test]
fn a_registration_discover_is_for_any_pc() {
    let discover = Discover::parse(REGISTER_PORT, REGISTER_DISCOVER).unwrap();
    assert_eq!(
        discover,
        Discover {
            purpose: Purpose::Register,
            importer: None,
            camera: Ipv4Addr::new(192, 168, 4, 100),
        }
    );
    assert!(discover.is_for("FUJIMOD"));
    assert_eq!(
        discover.notify("FUJIMOD"),
        b"NOTIFY * HTTP/1.1\r\nHOST: 192.168.4.100:51540\r\nIMPORTER: FUJIMOD\r\n"
    );
}

#[test]
fn the_x70_discover_parses_past_its_raw_host_port_byte() {
    // X70 1.10's DISCOVER for registration, as the emulated camera sends it.
    let datagram = b"DISCOVER * HTTP/1.1\r\nMX:3\r\nHOST:192.168.1.255:\xe8\r\nDSCADDR:192.168.1.100\r\nSERVICE:PCAUTOSAVE/1.0\r\n";
    let discover = Discover::parse(REGISTER_PORT, datagram).unwrap();
    assert_eq!(discover.camera, Ipv4Addr::new(192, 168, 1, 100));
    assert_eq!(discover.importer, None);
}

#[test]
fn an_import_discover_is_for_the_registered_pc_only() {
    // X70 1.10's DISCOVER for an import into the PC it registered as FUJIMOD.
    let datagram = b"DISCOVER FUJIMOD HTTP/1.1\r\nMX:3\r\nHOST:192.168.1.255:\xc4\r\nDSCADDR:192.168.1.100\r\nSERVICE:PCAUTOSAVE/1.0\r\n";
    let discover = Discover::parse(IMPORT_PORT, datagram).unwrap();
    assert_eq!(discover.purpose, Purpose::Import);
    assert_eq!(discover.importer.as_deref(), Some("FUJIMOD"));
    assert!(discover.is_for("FUJIMOD"));
    assert!(!discover.is_for("OTHER-PC"));
}

#[test]
fn malformed_discovers_are_refused() {
    assert!(Discover::parse(55740, REGISTER_DISCOVER).is_err());
    assert!(Discover::parse(REGISTER_PORT, b"NOTIFY * HTTP/1.1\r\nDSCADDR:1.2.3.4\r\n").is_err());
    assert!(Discover::parse(REGISTER_PORT, b"DISCOVER * HTTP/1.1\r\nMX:3\r\n").is_err());
    assert!(Discover::parse(REGISTER_PORT, b"DISCOVER * HTTP/1.1\r\nDSCADDR:camera\r\n").is_err());
    assert!(Discover::parse(REGISTER_PORT, b"").is_err());
}

#[test]
fn a_registration_learns_the_pc_folder() {
    let bytes = b"REGISTER * HTTP/1.1\r\nHOST:203.0.113.10:51542\r\nDSCNAME:FUJIFILM-X100T\r\nDSCMODEL:X100T\r\n";
    assert!(complete(bytes));
    assert!(!complete(&bytes[..bytes.len() - 1]));
    let request = Request::parse(bytes).unwrap();
    assert_eq!(
        request,
        Request {
            purpose: Purpose::Register,
            camera_name: Some("FUJIFILM-X100T".into()),
            model: Some("X100T".into()),
        }
    );
    assert_eq!(
        request.answer(),
        b"HTTP/1.1 200 OK\r\nFOLDER: guest\r\nServiceName: PCAUTOSAVE/1.0\r\n"
    );
}

#[test]
fn an_import_is_acknowledged() {
    let request = Request::parse(
        b"IMPORT /guest HTTP/1.1\r\nHOST:192.168.1.3:51541\r\nDSCNAME:FUJIFILM-X70-CAFE\r\nDSCPORT:55740\r\n",
    )
    .unwrap();
    assert_eq!(request.purpose, Purpose::Import);
    assert_eq!(request.camera_name.as_deref(), Some("FUJIFILM-X70-CAFE"));
    assert_eq!(request.answer(), b"HTTP/1.1 200 OK\r\n");
    assert!(Request::parse(b"DELETE * HTTP/1.1\r\n").is_err());
}

#[test]
fn the_camera_accepts_notify_with_ok() {
    assert!(accepted(b"HTTP/1.1 200 OK\r\n"));
    assert!(!accepted(b"HTTP/1.1 403 Forbidden\r\n"));
}
