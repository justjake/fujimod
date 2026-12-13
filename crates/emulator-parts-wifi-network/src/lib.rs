//! The network a Wi-Fi module's data path reaches: virtual access points
//! with their IPv4 services, and a phone that joins the access point the
//! camera serves. Peers consume and produce Ethernet frames only.
pub mod pc;
pub mod phone;
pub mod phone_tcp;
pub mod virtual_network;
pub mod wpa2;
