// Adapted from fuji-bridge; see THIRD_PARTY.md.
use uuid::Uuid;

pub struct FujiBle;

impl FujiBle {
    pub const COMPANY_ID: u16 = 0x04d8;

    // Secure pairing (X100VI fw >= 1.31): read STATUS, write back with last byte 0x20, then identify.
    pub const SECURE_PAIR_SERVICE: Uuid = Uuid::from_u128(0x123d8f06_62a1_4935_9322_833c531ee225);
    pub const SECURE_STATUS: Uuid = Uuid::from_u128(0xf557d96b_8284_4667_8793_b971c1deca2a);

    // Basic pairing (older firmware): write 4-byte token from pairing advertisement.
    pub const BASIC_PAIR_SERVICE: Uuid = Uuid::from_u128(0x91f1de68_dff6_466e_8b65_ff13b0f16fb8);
    pub const BASIC_TOKEN: Uuid = Uuid::from_u128(0xaba356eb_9633_4e60_b73f_f52516dbd671);

    /// Client name shown by the body.
    pub const IDENTITY: Uuid = Uuid::from_u128(0x85b9163e_62d1_49ff_a6f5_054b4630d4a1);

    pub const CONFIG_SERVICE: Uuid = Uuid::from_u128(0x4c0020fe_f3b6_40de_acc9_77d129067b14);
    /// Indication 1 (AP_STATE): 0x01 = AP up, 0x00 = busy.
    pub const INDICATION_1: Uuid = Uuid::from_u128(0xa68e3f66_0fcc_4395_8d4c_aa980b5877fa);
    pub const INDICATION_2: Uuid = Uuid::from_u128(0xbd17ba04_b76b_4892_a545_b73ba1f74dae);
    pub const DATE_SYNC_STATE: Uuid = Uuid::from_u128(0xf9150137_5d40_4801_a8dc_f7fc5b01da50);
    pub const GEOTAG_UPDATE: Uuid = Uuid::from_u128(0xad06c7b7_f41a_46f4_a29a_712055319122);
    pub const NOTIFICATION_6: Uuid = Uuid::from_u128(0xe6692c5c_b7cd_44f4_95fc_eda07ce32560);
    pub const NOTIFICATION_3: Uuid = Uuid::from_u128(0x7170fd5a_56d9_4c19_b043_7a7047d8e1a0);

    pub const WIFI_SERVICE: Uuid = Uuid::from_u128(0x4e941240_d01d_46b9_a5ea_67636806830b);
    pub const SSID: Uuid = Uuid::from_u128(0xbf6dc9cf_3606_4ec9_a4c8_d77576e93ea4);
    pub const PASSWORD: Uuid = Uuid::from_u128(0xe809256a_915c_4967_92e8_53b7d4cad213);
    pub const NOTIFICATION_5: Uuid = Uuid::from_u128(0x75823784_fbb7_4b71_abae_cd9a34072e3c);
    pub const LOCATION_SYNC_ENABLED: Uuid = Uuid::from_u128(0xaab609c4_94dd_4d89_bc60_665d5090b828);
    pub const NOTIFICATION_8: Uuid = Uuid::from_u128(0x2a125640_706d_4dd1_b420_c0f4ab93c361);
    pub const NOTIFICATION_9: Uuid = Uuid::from_u128(0x82a9f452_c5ce_4ef5_8203_3fc9a47f8171);
    pub const NOTIFICATION_10: Uuid = Uuid::from_u128(0xdeef7187_3f43_4364_9e22_11a8c8a15951);
    pub const GEOTAG_INTERVAL: Uuid = Uuid::from_u128(0xc95d91ae_b247_4d6d_8661_7dd5d6a0f85b);

    pub const SHUTTER_SERVICE: Uuid = Uuid::from_u128(0x6514eb81_4e8f_458d_aa2a_e691336cdfac);
    /// FUNCTION_LAUNCH_REQUEST: 1 ImportImage, 3 InCameraViewing (used by XApp for imports), 4 RemoteShooting.
    pub const WIFI_WAKE: Uuid = Uuid::from_u128(0x600655e6_3637_42f1_8fb2_44efc5c63b13);
    pub const IMPORT_FUNCTION: [u8; 2] = [0x03, 0x00];

    pub const SECURE_PAIRING_ADVERT: Uuid = Uuid::from_u128(0xa9d2b304_e8d6_4902_8336_352b772d7597);
    pub const RECONNECT_ADVERT: Uuid = Uuid::from_u128(0x804daa8e_ffeb_4ab3_8e75_6edd7303208d);
    pub const LEGACY_ADVERT_1: Uuid = Uuid::from_u128(0xaf854c2e_b214_458e_97e2_912c4ecf2cb8);
    pub const LEGACY_ADVERT_2: Uuid = Uuid::from_u128(0x117c4142_edd4_4c77_8696_dd18eebb770a);

    // Settings backup over BLE.
    pub const STATE_SERVICE: Uuid = Uuid::from_u128(0x4c0020fe_f3b6_40de_acc9_77d129067b14);
    pub const FILE_SERVICE: Uuid = Uuid::from_u128(0xaf854c2e_b214_458e_97e2_912c4ecf2cb8);
    pub const BACKUP_REQUEST: Uuid = Uuid::from_u128(0xf14e7a88_6f57_4872_a69b_b47ef3295c9b);
    pub const BACKUP_STATE: Uuid = Uuid::from_u128(0x11438c83_cfb0_4511_841b_759e0d2321c8);
    pub const FILE_INDEX: Uuid = Uuid::from_u128(0x051dd980_df9d_4472_a2e1_35811dd24ee1);
    pub const FILE_PARTIAL_SIZE: Uuid = Uuid::from_u128(0x7f3400fe_17e7_4b80_8a0e_81b0343c1b49);
    pub const FILE_INFORMATION: Uuid = Uuid::from_u128(0xc922ac69_9480_4348_8f4b_9ee29bc30d1d);
    pub const FILE_PARTIAL_DATA: Uuid = Uuid::from_u128(0xac0c799a_fa6c_4df5_bbc5_bb95cce7e6ea);
    pub const FILE_TRANSACTION_STATE: Uuid =
        Uuid::from_u128(0x2e27ed9f_5506_41cd_ba48_dac06669ad95);
    pub const FILE_TRANSFER_RESULT: Uuid = Uuid::from_u128(0x68052e8a_fb91_404f_8847_0eb4be24308c);

    /// Advertised service UUIDs used for scan filtering.
    pub const ADVERTISED_SERVICES: [Uuid; 5] = [
        Self::RECONNECT_ADVERT,
        Self::SECURE_PAIR_SERVICE,
        Self::SECURE_PAIRING_ADVERT,
        Self::LEGACY_ADVERT_1,
        Self::LEGACY_ADVERT_2,
    ];

    /// Characteristics subscribed to in libfuji order, paired with `is_indication` (important on Android CCCD).
    pub const SUBSCRIPTIONS: [(Uuid, bool); 13] = [
        (Self::INDICATION_1, true),
        (Self::INDICATION_2, true),
        (Self::DATE_SYNC_STATE, false),
        (Self::GEOTAG_UPDATE, false),
        (Self::NOTIFICATION_3, false),
        (Self::SSID, false),
        (Self::NOTIFICATION_5, false),
        (Self::NOTIFICATION_6, false),
        (Self::LOCATION_SYNC_ENABLED, false),
        (Self::NOTIFICATION_8, false),
        (Self::NOTIFICATION_9, false),
        (Self::NOTIFICATION_10, false),
        (Self::GEOTAG_INTERVAL, false),
    ];
}
