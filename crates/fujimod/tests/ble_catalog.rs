#![cfg(any(
    target_vendor = "apple",
    target_os = "android",
    target_os = "linux",
    target_os = "windows"
))]
use fujimod::camera;
#[path = "../src/camera/ble_native/catalog.rs"]
mod catalog;
use btleplug::api::{CharPropFlags as Flags, Characteristic, PeripheralProperties};
use camera::bluetooth::{AdvertKind, Error, FujiBle, Uuid};
use catalog::{Catalog, candidate, write_limit};

fn characteristic(uuid: u128, service: u128, properties: Flags) -> Characteristic {
    Characteristic {
        uuid: Uuid::from_u128(uuid),
        service_uuid: Uuid::from_u128(service),
        properties,
        descriptors: Default::default(),
    }
}
#[test]
fn manufacturer_payload_and_names_are_preserved_without_prefix_guessing() {
    let mut props = PeripheralProperties {
        local_name: Some("local".into()),
        advertisement_name: Some("advertised".into()),
        ..Default::default()
    };
    props
        .manufacturer_data
        .insert(FujiBle::COMPANY_ID, vec![2, 4, 3, 2, 1]);
    let found = candidate(17, &props).unwrap();
    assert_eq!(found.peer, 17);
    assert_eq!(found.local_name, b"advertised");
    assert_eq!(found.advertisement.kind, AdvertKind::BasicPairing);
    assert_eq!(found.advertisement.token, Some([4, 3, 2, 1]));
    props.advertisement_name = None;
    assert_eq!(candidate((), &props).unwrap().local_name, b"local");
    // These are payload bytes, even when the first two match the company ID.
    props
        .manufacturer_data
        .insert(FujiBle::COMPANY_ID, vec![0xd8, 0x04, 1, 9]);
    let found = candidate((), &props).unwrap();
    assert_eq!(found.advertisement.kind, AdvertKind::Other);
    assert_eq!(found.advertisement.tag, [0x04, 1, 9]);
    props
        .manufacturer_data
        .insert(FujiBle::COMPANY_ID, vec![2, 1]);
    assert!(candidate((), &props).is_none());
}
#[test]
fn service_only_discovery_uses_existing_parser_and_does_not_invent_a_name() {
    let mut props = PeripheralProperties::default();
    assert!(candidate((), &props).is_none());
    props.services.push(FujiBle::FILE_SERVICE);
    let found = candidate((), &props).unwrap();
    assert_eq!(found.advertisement.kind, AdvertKind::Basic);
    assert!(found.local_name.is_empty());
    props.manufacturer_data.insert(0x1234, vec![2, 1, 2, 3, 4]);
    assert_eq!(
        candidate((), &props).unwrap().advertisement.kind,
        AdvertKind::Basic
    );
}
#[test]
fn duplicate_services_are_ambiguous_at_use_and_identical_records_deduplicate() {
    let a = characteristic(1, 10, Flags::READ | Flags::WRITE | Flags::INDICATE);
    let b = characteristic(1, 20, Flags::READ | Flags::WRITE | Flags::INDICATE);
    let catalog = Catalog::new([a.clone(), b]).unwrap();
    let uuid = a.uuid;
    assert!(catalog.has(uuid));
    assert!(matches!(catalog.read(uuid), Err(Error::Transport(_))));
    assert!(catalog.write(uuid).is_err());
    assert!(catalog.subscription(uuid, true).is_err());
    let catalog = Catalog::new([a.clone(), a]).unwrap();
    assert!(catalog.read(uuid).is_ok());
    assert!(catalog.write(uuid).is_ok());
    assert!(catalog.subscription(uuid, true).is_ok());
    let missing = Uuid::from_u128(999);
    assert!(!catalog.has(missing));
    assert!(matches!(catalog.read(missing),Err(Error::Missing(id)) if id==missing));
}
#[test]
fn operations_require_exact_properties_and_subscription_mode() {
    let catalog = Catalog::new([
        characteristic(1, 10, Flags::WRITE_WITHOUT_RESPONSE),
        characteristic(2, 10, Flags::NOTIFY),
        characteristic(3, 10, Flags::INDICATE),
        characteristic(4, 10, Flags::NOTIFY | Flags::INDICATE),
    ])
    .unwrap();
    assert!(matches!(
        catalog.write(Uuid::from_u128(1)),
        Err(Error::Unsupported)
    ));
    assert!(catalog.read(Uuid::from_u128(2)).is_err());
    for (uuid, indication) in [(2, false), (3, true)] {
        assert!(
            catalog
                .subscription(Uuid::from_u128(uuid), indication)
                .is_ok()
        );
        assert!(
            catalog
                .subscription(Uuid::from_u128(uuid), !indication)
                .is_err()
        );
    }
    for indication in [false, true] {
        assert!(
            catalog
                .subscription(Uuid::from_u128(4), indication)
                .is_err()
        );
    }
}
#[test]
fn write_bound_is_single_att_payload_and_never_exceeds_attribute_limit() {
    for mtu in 0..23 {
        assert_eq!(write_limit(mtu), 0);
    }
    assert_eq!(write_limit(23), 20);
    assert_eq!(write_limit(247), 244);
    assert_eq!(write_limit(517), 512);
    assert_eq!(write_limit(u16::MAX), 512);
}
