import { connectorLabel } from './side.ts';
import type { PhysicalControls } from 'fujimod';

const names: Record<string, string> = {
  sd_card_slot: 'SD card slot',
  memory_card_slot: 'SD card slot',
  memory_card_slot_cover: 'SD card slot cover',
  tripod_socket: 'Tripod socket',
  lcd_touchscreen: 'LCD monitor',
  touch_screen: 'LCD monitor',
  'dc-in': 'DC input',
  battery_latch: 'Battery latch',
  battery_chamber_cover_latch: 'Battery chamber cover latch',
  'hot-shoe': 'Hot shoe',
  hdmi: 'HDMI',
  usb: 'USB',
  remote: 'Microphone / Remote release',
  lcd_monitor: 'LCD monitor',
  touchscreen: 'LCD monitor',
  wifi_button: 'Wi-Fi button',
  af_ae_lock_button: 'AF-L / AE-L button',
  disp_back_button: 'DISP/BACK button',
  movie_record_button: 'Movie-record button',
  movie_recording_button: 'Movie-record button',
  menu_ok_button: 'MENU/OK button',
  quick_menu_button: 'Q button',
  power_switch: 'ON/OFF switch',
};
const actions: Record<string, string> = {
  press: 'Center press',
  decrease: 'Left',
  increase: 'Right',
  up: 'Up',
  down: 'Down',
  left: 'Left',
  right: 'Right',
};
export function label(model: string, id: string, controls?: PhysicalControls) {
  const [key, action] = id.split('.');
  const title =
    connectorLabel(model, key) ??
    names[key] ??
    controls?.controls[key]?.name?.split(' / ')[0] ??
    key.replaceAll(/[_-]/g, ' ').replace(/^./, (c) => c.toUpperCase());
  return action ? title + ' · ' + (actions[action] ?? action) : title;
}
