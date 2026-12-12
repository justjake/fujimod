import type { Firmware } from '../catalog';
import { sha256 } from '../patch/patcher';
import { firmwareDownloads } from './firmware-downloads';
import { sharingUrl } from '../sharing-server';

export type MirroredFirmware = Pick<Firmware, 'id' | 'model' | 'version' | 'sha256' | 'bytes'>;

/** Read the mirror once and validate before importing into browser storage. */
export async function fetchFirmware(
  firmware: MirroredFirmware,
  progress?: (received: number) => void,
): Promise<{ fileName: string; bytes: ArrayBuffer }> {
  const source = firmwareDownloads[firmware.id];
  if (!source) throw Error('No download mirror is available for this firmware.');
  const response = await fetch(sharingUrl(`/proxy?url=${encodeURIComponent(source)}`));
  if (!response.ok || !response.body) throw Error(`Firmware download failed (${response.status}).`);
  const bytes = new Uint8Array(firmware.bytes);
  let received = 0;
  // Safari's ReadableStream is not async iterable; read it explicitly.
  const reader = response.body.getReader();
  for (let read = await reader.read(); !read.done; read = await reader.read()) {
    const chunk = read.value;
    if (received + chunk.byteLength > bytes.byteLength)
      throw Error('The downloaded firmware failed its integrity check.');
    bytes.set(chunk, received);
    received += chunk.byteLength;
    progress?.(received);
  }
  if (received !== firmware.bytes || (await sha256(bytes)) !== firmware.sha256)
    throw Error('The downloaded firmware failed its integrity check.');
  return { fileName: new URL(source).pathname.split('/').pop()!, bytes: bytes.buffer };
}
