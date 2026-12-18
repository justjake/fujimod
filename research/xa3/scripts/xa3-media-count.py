# /// script
# dependencies = ["libusb-package", "pyusb"]
# ///

"""Count the files exposed by a USB-connected X-A3."""

import argparse
import struct
import sys

import libusb_package
from usb.core import USBError
from usb.util import claim_interface, dispose_resources


HEADER = struct.Struct("<IHHI")
RESPONSE_OK = 0x2001
OPEN_SESSION = 0x1002
CLOSE_SESSION = 0x1003
GET_STORAGE_IDS = 0x1004
GET_NUM_OBJECTS = 0x1006
FOLDER_FORMAT = 0x3001
MEDIA_FORMATS = {"JPEG": 0x3801, "RAF": 0xB103, "MOV": 0x300D}
TIMEOUT_MS = 5000


class PTPError(Exception):
    pass


class PTP:
    def __init__(self, camera):
        self.camera = camera
        self.transaction = 0

    def read_container(self, buffer):
        while len(buffer) < HEADER.size:
            buffer.extend(self.camera.read(0x82, 65536, timeout=TIMEOUT_MS))
        length, kind, code, transaction = HEADER.unpack_from(buffer)
        if not HEADER.size <= length <= 4096:
            raise PTPError(f"PTP container length is abnormal ({length}).")
        while len(buffer) < length:
            buffer.extend(self.camera.read(0x82, 65536, timeout=TIMEOUT_MS))
        payload = bytes(buffer[HEADER.size:length])
        del buffer[:length]
        return kind, code, transaction, payload

    def request(self, operation, *arguments):
        params = struct.pack(f"<{len(arguments)}I", *arguments)
        tid = self.transaction
        self.transaction += 1
        request = HEADER.pack(HEADER.size + len(params), 1, operation, tid) + params
        if self.camera.write(0x01, request, timeout=TIMEOUT_MS) != len(request):
            raise PTPError("PTP command was not sent completely.")
        buffer = bytearray()
        kind, code, transaction, payload = self.read_container(buffer)
        data = b""
        if kind == 2 and code == operation and transaction == tid:
            data = payload
            kind, code, transaction, payload = self.read_container(buffer)
        if kind != 3 or transaction != tid:
            raise PTPError("PTP response does not match the request.")
        if code != RESPONSE_OK:
            raise PTPError(f"PTP command 0x{operation:04X} returned 0x{code:04X}.")
        return data, payload

    def storage_ids(self):
        data, _ = self.request(GET_STORAGE_IDS)
        if len(data) < 4 or len(data) % 4:
            raise PTPError("PTP storage list length is abnormal.")
        count, *ids = struct.unpack(f"<{len(data) // 4}I", data)
        if count != len(ids) or not ids:
            raise PTPError("Camera did not report a readable storage medium.")
        return ids

    def count_objects(self, storage, object_format):
        _, response = self.request(GET_NUM_OBJECTS, storage, object_format, 0)
        if len(response) != 4:
            raise PTPError("PTP file count response length is abnormal.")
        return struct.unpack("<I", response)[0]


def count_files(breakdown=False):
    camera = libusb_package.find(idVendor=0x04CB, idProduct=0x02CE)
    if camera is None:
        raise PTPError("No Fujifilm X-A3 connected via USB was detected.")
    try:
        claim_interface(camera, 0)
        ptp = PTP(camera)
        ptp.request(OPEN_SESSION, 1)
        try:
            total = folders = 0
            by_format = dict.fromkeys(MEDIA_FORMATS, 0) if breakdown else {}
            for storage in ptp.storage_ids():
                total += ptp.count_objects(storage, 0)
                folders += ptp.count_objects(storage, FOLDER_FORMAT)
                for name in by_format:
                    by_format[name] += ptp.count_objects(storage, MEDIA_FORMATS[name])
            if folders > total:
                raise PTPError("The number of folders reported by the camera exceeds the total object count.")
            files = total - folders
            if breakdown:
                other = files - sum(by_format.values())
                if other < 0:
                    raise PTPError("The number of categories reported by the camera does not match the total file count.")
                by_format["Other"] = other
        except (PTPError, USBError):
            try:
                ptp.request(CLOSE_SESSION)
            except (PTPError, USBError) as error:
                print(f"Failed to close camera session: {error}", file=sys.stderr)
            raise
        ptp.request(CLOSE_SESSION)
        return files, by_format
    finally:
        dispose_resources(camera)


def main():
    parser = argparse.ArgumentParser(description="Count files on an X-A3 connected via USB.")
    parser.add_argument("--breakdown", action="store_true", help="Also show counts of JPEG, RAF, MOV, and other files.")
    options = parser.parse_args()
    try:
        count, by_format = count_files(options.breakdown)
    except (PTPError, USBError) as error:
        print(error, file=sys.stderr)
        return 1
    print(f"X-A3 file count (excluding folders): {count}")
    for name, format_count in by_format.items():
        print(f"{name}: {format_count}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
