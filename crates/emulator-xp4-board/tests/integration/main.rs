//! Every integration test of this crate, linked into one test binary.

mod bank_control;

mod bus_dram;

mod byte_i2c;
mod card_media;
mod coherent_scanout;
mod decompressor;
mod ff61_controller;
mod functional_system_control;
mod imaging_frame_start_pulse;
mod imaging_frame_timing;
mod io_groups;
mod jpeg_decoder;
mod lens_link;
mod low_rom_alias;
mod mali_v61;
mod movie_audio;
mod nor_read_bounds;
mod nor_read_gate;
mod panel_owner;
mod pl011;
mod power_accessory_status;
mod power_battery_sample;
mod power_command_output;
mod power_eye_sensor;
mod power_input;
mod register_blocks;
mod request_acknowledgment;
mod sensor_single_read;
mod sensor_trigger_channels;
mod spi3_controller;
mod spi_dma;
mod stabilizer_link;
mod standalone_dma;
mod still_develop;
mod still_dsp;
mod still_resize;
mod support;
mod write_ranges;
