//! XP4 power serial links, SPI, I2C, ADC, RTC, timers, requests, temperature, SD host, USB PHY, face detector and filter engine.
pub mod adc;
pub mod checksum_power_serial;
pub mod countdown_timers;
pub mod face_detector;
pub mod filter_engine;
pub mod interval_timers;
pub mod power_serial;
pub mod register_bank;
pub mod request_acknowledgment;
pub mod requests;
pub mod rtc;
pub mod sd;
pub mod spi;
pub mod gfx100s_bis;
pub mod stabilizer_link;
pub mod temperature;
pub mod context_sink;
pub mod movdc_context;
pub mod frontend_reset;
pub mod frontend_readback;
pub mod hdmi_control;
pub mod hdmi_offline;
pub mod hdmi_input;
pub mod usb_condition;
pub mod usb_phy;

pub mod i2c;
