"""Typed host client for a Rust board and its execution session."""

from __future__ import annotations

import base64
import json
import math
import sys
import weakref
from collections.abc import Buffer, Mapping, Sequence
from dataclasses import dataclass
from os import PathLike, fspath
from pathlib import Path
from typing import Literal, Protocol, Self, TypedDict, TypeGuard, cast

from fujimod._native import emulator as _native

from .. import perf as _perf
from .definition import Definition, Xp4Definition
from .processor import Processor

BootStatus = Literal["rec", "running", "instruction-limit", "stopped"]
ExecutionPolicy = Literal["exact", "interactive"]


class BootReport(TypedDict):
    """Passive observation returned by :meth:`Board.boot_to_rec`."""

    status: BootStatus
    instructions: int
    virtual_ticks: int
    ui_mode: int
    system_mode: int
    menu_active: int
    pending_mode: int
    menu_node: int
    pending: bool
    setup_presses: int
    translation_cache_size_bytes: int
    failure: str | None


@dataclass(frozen=True)
class ScanoutFrame:
    """One passive read of a modeled display pipe."""

    raw: bytes
    rgb: bytes | None
    state: dict[str, object]
    width: int
    height: int


def _is_json_object(value: object) -> TypeGuard[dict[str, object]]:
    return isinstance(value, dict) and all(isinstance(key, str) for key in value)


def _json_object(value: object) -> dict[str, object]:
    if not _is_json_object(value):
        raise TypeError("Native JSON result must be a string-keyed object")
    return value


class BoardState(dict[str, object]):
    """Diagnostic board state with direct complete-state equality."""

    def __init__(
        self, diagnostic: dict[str, object], native: _native.BoardState
    ) -> None:
        super().__init__(diagnostic)
        self._native = native
        self._complete: dict[str, object] | None = None

    def _load_complete(self) -> None:
        if self._complete is None:
            self._complete = _json_object(json.loads(self._native.json()))
            self.update(self._complete)

    def __getitem__(self, key: str) -> object:
        if key not in self:
            self._load_complete()
        return super().__getitem__(key)

    def get(self, key: object, default: object = None) -> object:
        if not isinstance(key, str) or key not in self:
            self._load_complete()
        return super().get(key, default)

    def __eq__(self, other: object) -> bool:
        if isinstance(other, BoardState):
            return self._native == other._native
        return dict.__eq__(self, other)

    def __ne__(self, other: object) -> bool:
        return not self == other

    __hash__ = None

    def diff(self, other: BoardState) -> str | None:
        """First structural difference from another captured state."""
        if not isinstance(other, BoardState):
            raise TypeError("state comparison requires another BoardState")
        return self._native.diff(other._native)


def _boot_report(value: object) -> BootReport:
    report = _json_object(value)
    status = report.get("status")
    if status not in ("rec", "running", "instruction-limit", "stopped"):
        raise RuntimeError("Native boot report has an unknown status")
    failure = report.get("failure")
    if failure is not None and not isinstance(failure, str):
        raise RuntimeError("Native boot report failure must be text or None")
    result: BootReport = {
        "status": cast(BootStatus, status),
        "instructions": _report_integer(report, "instructions"),
        "virtual_ticks": _report_integer(report, "virtual_ticks"),
        "ui_mode": _report_integer(report, "ui_mode"),
        "system_mode": _report_integer(report, "system_mode"),
        "menu_active": _report_integer(report, "menu_active"),
        "pending_mode": _report_integer(report, "pending_mode"),
        "menu_node": _report_integer(report, "menu_node"),
        "pending": _report_boolean(report, "pending"),
        "setup_presses": _report_integer(report, "setup_presses"),
        "translation_cache_size_bytes": _report_integer(
            report, "translation_cache_size_bytes"
        ),
        "failure": failure,
    }
    return result


def _report_integer(report: dict[str, object], name: str) -> int:
    value = report.get(name)
    if type(value) is not int or value < 0:
        raise RuntimeError(f"Native boot report {name} must be a nonnegative integer")
    return value


def _report_boolean(report: dict[str, object], name: str) -> bool:
    value = report.get(name)
    if type(value) is not bool:
        raise RuntimeError(f"Native boot report {name} must be a boolean")
    return value


class Board:
    """Own one native board and its execution session.

    Construct a board from resolved graph facts and bytes whose identities
    match ``Definition.assets``. Use ``with`` or call :meth:`close` to release
    native execution resources promptly.
    """

    def __init__(
        self, definition: Definition | Xp4Definition, assets: Mapping[str, Buffer]
    ) -> None:
        if not isinstance(definition, (Definition, Xp4Definition)):
            raise TypeError("definition must be a Definition or Xp4Definition")
        if type(definition.quantum) is not int or definition.quantum < 1:
            raise ValueError("Board quantum must be a positive integer")
        if not isinstance(assets, Mapping):
            raise TypeError("assets must map declared asset IDs to bytes")
        if any(type(asset_id) is not str for asset_id in assets):
            raise TypeError("asset IDs must be strings")
        for asset_id, data in assets.items():
            if not isinstance(data, Buffer):
                raise TypeError(f"asset {asset_id} must be bytes-like")
        loaded = {asset_id: bytes(data) for asset_id, data in assets.items()}
        declared = {asset.id: asset for asset in definition.assets}
        for asset in declared.values():
            if asset.id not in loaded:
                raise ValueError(f"missing input asset {asset.id}")
            if len(loaded[asset.id]) != asset.size:
                raise ValueError(f"input asset {asset.id} size differs")
        if set(declared) != set(loaded):
            raise ValueError("undeclared input assets")
        images = []
        for image in definition.images:
            if image.asset not in loaded:
                raise ValueError("Image names an undeclared asset: " + image.asset)
            images.append((image, loaded[image.asset]))
        self.quantum = definition.quantum
        if isinstance(definition, Definition):
            if definition.engine not in ("unicorn", "hypervisor"):
                raise ValueError("engine must be 'unicorn' or 'hypervisor'")
            if definition.mode not in ("strict", "discovery"):
                raise ValueError("mode must be 'strict' or 'discovery'")
            if definition.translation_cache_size_bytes is not None and (
                type(definition.translation_cache_size_bytes) is not int
                or not (1 << 20) <= definition.translation_cache_size_bytes < (1 << 32)
            ):
                raise ValueError(
                    "translation_cache_size_bytes must be an integer between 1 MiB and 4 GiB"
                )
        if isinstance(definition, Xp4Definition):
            if any(image.core is not None for image, _ in images):
                raise ValueError("XP4 input images require physical addresses")
            if definition.storage is not None and definition.storage not in loaded:
                raise ValueError(
                    "Storage names an undeclared asset: " + definition.storage
                )
            if any(asset not in loaded for asset in definition.card_files.values()):
                raise ValueError("Card file names an undeclared asset")
            self._native = _native.Board.from_xp4(
                json.dumps(dict(definition.options)),
                storage_image=None
                if definition.storage is None
                else loaded[definition.storage],
                card_files=[
                    (name, loaded[asset])
                    for name, asset in definition.card_files.items()
                ],
            )
        else:
            self._native = _native.Board(
                json.dumps(dict(definition.execution)),
                json.dumps(dict(definition.devices)),
                json.dumps(dict(definition.scene)),
                loaded,
                dict(definition.adapters),
                execution_mode=definition.mode,
                continue_refusals=definition.continue_refusals,
                engine=definition.engine,
                translation_cache_size_bytes=definition.translation_cache_size_bytes,
            )
        try:
            for image, data in images:
                if image.core is None:
                    self._native.physical_write(image.address, data)
                else:
                    self._native.mem_write(image.core, image.address, data)
        except BaseException:
            self._native.close()
            raise
        self._adopt_native(self._native, self.quantum, boot_capable=False)

    @classmethod
    def from_inputs(
        cls,
        *,
        configuration_id: str,
        overlays: Sequence[str] = (),
        update: str | PathLike[str],
        boot_rom: str | PathLike[str] | None = None,
        card_image: str | PathLike[str] | None = None,
        card_files: Mapping[str, str | PathLike[str]] | None = None,
        second_card_image: str | PathLike[str] | None = None,
        second_card_files: Mapping[str, str | PathLike[str]] | None = None,
        scene: str | PathLike[str] | None = None,
        nand: str | PathLike[str] | None = None,
        settings: str | PathLike[str] | None = None,
        clock_seconds_2000: int | None = None,
        preferred_languages: Sequence[str] = (),
        camera: str | PathLike[str] | None = None,
        access_point: Mapping[str, object] | None = None,
        phone: Mapping[str, object] | None = None,
        capability_reply: Sequence[int] | None = None,
        camera_settings: Mapping[str, str] | None = None,
        flash_seeds: Sequence[tuple[int, str | PathLike[str]]] = (),
        engine: str | None = None,
        cpu_backend: Literal["unicorn", "dynarmic"] | None = None,
        execution_policy: ExecutionPolicy | None = None,
        unicorn_workers: bool | None = None,
        poll_loops: bool | None = None,
        handover: bool = False,
        handover_cache: str | PathLike[str] | None = None,
        handover_cache_max: int | None = None,
        handover_process_settings: Mapping[str, str | None] | None = None,
        manifest: str | PathLike[str] | None = None,
        application_plan: str | PathLike[str] | None = None,
        discovery: bool = False,
        quantum: int | None = None,
        instruction_rate: tuple[int, int] | None = None,
    ) -> Self:
        """Boot a catalog runtime from files selected by the caller.

        ``configuration_id`` selects a catalog run configuration. Its body
        and firmware references are resolved by the catalog, not supplied as
        separate caller identities.

        ``overlays`` selects named catalog overlays in order. Each overlay
        must apply to the selected run configuration.

        ``update`` is required. ROM starts require ``boot_rom``. XP4 and
        X-Processor Pro runs accept startup files through ``application_plan``.
        ``card_image`` and ``card_files`` supply explicit SD card media.
        ``second_card_image`` and ``second_card_files`` supply the card in SD
        slot 2 of an XP5 loader start on a body with two slots.
        ``scene`` loads the selected board's scene document.
        ``cpu_backend`` overrides the selected Cortex-A7 or Cortex-R5F engine.
        ``execution_policy`` selects ``exact`` or ``interactive`` when constructing
        an XP5 board. If omitted, the XP5 board starts with the exact policy.
        ``unicorn_workers`` and ``poll_loops`` select per-board XP5 execution
        options, defaulting to False and True respectively. They never read
        process environment settings.
        ``handover=True`` runs an XP5 Hypervisor ROM, SD-card or setup start
        through its EL3 stages on Unicorn before returning the board at EL1.
        Guest time and instruction counts include those stages. An explicit
        ``handover_cache`` directory reuses that boundary; its key includes
        the loaded native extension's SHA-256. ``handover_cache_max`` sets a
        per-firmware eviction budget (default 4 GiB), retaining the newest
        save even when it alone exceeds the budget. Caching requires Exact policy and
        ``handover_process_settings`` declaring every name in the Rust boot
        API's ``xp5::PROCESS_SETTINGS`` as a string or None (unset). The caller
        must supply the actual process values, held unchanged from before the
        first emulator use; some legacy devices cache them process-wide.
        This API does not read or set environment variables. Without that
        declaration or a directory, handover runs uncached.
        ``nand`` and
        ``settings`` supply optional persistent storage inputs. No file path
        is inferred from the selected configuration.

        ``clock_seconds_2000`` sets the real-time clock in seconds since
        2000-01-01, or uses the configuration's default if None. Must be
        an unsigned 32-bit integer if provided.

        ``preferred_languages`` supplies BCP 47 tags in preference order for
        stock first-start setup.

        ``camera`` is a camera directory holding the ``nand-<section>.bin.zst``
        files a configuration's power-on settings name, such as
        ``catalog/bodies/x70/cameras/reference``.

        ``access_point`` is one virtual MT5931 access point: SSID, BSSID,
        channel, RCPI, gateway, DNS servers, DNS name, TCP destination, host
        loopback port and optional NTP server. Absence leaves the endpoint
        without an RF peer.

        ``phone`` is a virtual phone (its station ``address``) that joins the
        access point the camera serves, as a phone joins it for a companion
        app. Absence leaves no phone.

        ``capability_reply`` is an explicit 20-byte MT5931 capability body,
        needed before stock Wi-Fi initialization accepts command 0x80. It is a
        declared fixture, not a recovered chip reply.

        ``flash_seeds`` supplies nonoverlapping (byte offset, path) ranges for XP5
        flash. File bytes override the installed image and any user profile records.

        ``execution_policy`` is the CPU policy an XP5 board opens with. Its
        scheduler windows, and so whether its A53 cores run on Hypervisor or
        Dynarmic A64, are chosen at opening; ``set_execution_policy`` later
        does not change them.

        ``camera_settings`` names the settings of the user profile an XP5
        loader start boots with, such as ``{"setup": "done", "language":
        "en"}``. The profile is built from the update file and the firmware's
        catalog settings layout; absence boots the flash as installed.
        """
        if type(handover) is not bool:
            raise TypeError("handover must be bool")
        if handover_process_settings is not None:
            if not isinstance(handover_process_settings, Mapping) or any(
                not isinstance(key, str)
                or (value is not None and not isinstance(value, str))
                for key, value in handover_process_settings.items()
            ):
                raise TypeError(
                    "handover_process_settings must map strings to strings or None"
                )
            if handover_cache is None:
                raise ValueError("handover_process_settings requires handover_cache")
        if handover_cache_max is not None:
            if handover_cache is None:
                raise ValueError("handover_cache_max requires handover_cache")
            if (
                type(handover_cache_max) is not int
                or not 0 < handover_cache_max < 1 << 64
            ):
                raise ValueError(
                    "handover_cache_max must be a positive unsigned 64-bit integer"
                )
        if handover_cache is not None:
            if not handover:
                raise ValueError("handover_cache requires handover=True")
            handover_cache = cls._input_path(handover_cache, "handover_cache")
        for name, value in (
            ("unicorn_workers", unicorn_workers),
            ("poll_loops", poll_loops),
        ):
            if value is not None and type(value) is not bool:
                raise TypeError(f"{name} must be bool or None")
        configuration_id = cls._identifier(configuration_id, "configuration_id")
        if isinstance(overlays, (str, bytes)) or not isinstance(overlays, Sequence):
            raise TypeError("overlays must be a sequence of catalog overlay IDs")
        selected_overlays = tuple(
            cls._identifier(overlay, "overlay ID") for overlay in overlays
        )
        if len(selected_overlays) != len(set(selected_overlays)):
            raise ValueError("overlays must contain unique catalog identities")
        update = cls._input_path(update, "update")
        boot_rom = None if boot_rom is None else cls._input_path(boot_rom, "boot_rom")
        card_image = (
            None if card_image is None else cls._input_path(card_image, "card_image")
        )
        scene = None if scene is None else cls._input_path(scene, "scene")
        if card_files is not None and not isinstance(card_files, Mapping):
            raise TypeError("card_files must map SD card file names to paths")
        selected_files = [
            (name, cls._input_path(path, "SD card file"))
            for name, path in (card_files or {}).items()
        ]
        if any(type(name) is not str or not name for name, _ in selected_files):
            raise TypeError("card_files keys must be nonempty strings")
        if second_card_image is not None:
            second_card_image = cls._input_path(second_card_image, "second_card_image")
        if second_card_files is not None and not isinstance(second_card_files, Mapping):
            raise TypeError("second_card_files must map SD card file names to paths")
        selected_second_files = [
            (name, cls._input_path(path, "SD card file"))
            for name, path in (second_card_files or {}).items()
        ]
        if any(type(name) is not str or not name for name, _ in selected_second_files):
            raise TypeError("second_card_files keys must be nonempty strings")
        manifest = None if manifest is None else cls._input_path(manifest, "manifest")
        if application_plan is not None:
            application_plan = cls._input_path(application_plan, "application_plan")
        nand = None if nand is None else cls._input_path(nand, "nand")
        settings = None if settings is None else cls._input_path(settings, "settings")
        camera = None if camera is None else fspath(camera)
        access_point_text = None
        if access_point is not None:
            if not isinstance(access_point, Mapping):
                raise TypeError("access_point must be a mapping or None")
            access_point_text = json.dumps(dict(access_point))
        phone_text = None
        if phone is not None:
            if not isinstance(phone, Mapping):
                raise TypeError("phone must be a mapping or None")
            phone_text = json.dumps(dict(phone))
        capability = None
        if capability_reply is not None:
            if isinstance(capability_reply, (str, bytes)):
                raise TypeError("capability_reply must be a sequence of byte values")
            capability = bytes(capability_reply)
            if len(capability) != 20:
                raise ValueError("capability_reply must contain 20 bytes")
        if isinstance(preferred_languages, (str, bytes)) or not isinstance(
            preferred_languages, Sequence
        ):
            raise TypeError("preferred_languages must be a sequence of BCP 47 tags")
        if any(not isinstance(tag, str) for tag in preferred_languages):
            raise TypeError("preferred_languages must contain strings")
        if clock_seconds_2000 is not None:
            if type(clock_seconds_2000) is bool or type(clock_seconds_2000) is not int:
                raise TypeError("clock_seconds_2000 must be a non-bool integer or None")
            if not 0 <= clock_seconds_2000 <= 0xFFFFFFFF:
                raise ValueError("clock_seconds_2000 must be in 0..=0xFFFFFFFF")
        if camera_settings is not None and not isinstance(camera_settings, Mapping):
            raise TypeError("camera_settings must map setting names to value names")
        selected_settings = dict(camera_settings or {})
        if any(
            type(key) is not str or type(value) is not str or not key or not value
            for key, value in selected_settings.items()
        ):
            raise TypeError(
                "camera_settings must map nonempty strings to nonempty strings"
            )
        native = _native.Board.from_inputs(
            configuration_id=configuration_id,
            overlays=overlays,
            update=update,
            boot_rom=boot_rom,
            card_image=card_image,
            card_files=selected_files,
            second_card_image=second_card_image,
            second_card_files=selected_second_files,
            scene=scene,
            nand=nand,
            settings=settings,
            clock_seconds_2000=clock_seconds_2000,
            preferred_languages=list(preferred_languages),
            camera=camera,
            access_point=access_point_text,
            phone=phone_text,
            capability_reply=capability,
            camera_settings=selected_settings,
            flash_seeds=list(flash_seeds),
            engine=engine,
            cpu_backend=cpu_backend,
            execution_policy=execution_policy,
            unicorn_workers=unicorn_workers,
            poll_loops=poll_loops,
            handover=handover,
            handover_cache=handover_cache,
            handover_cache_max=handover_cache_max,
            handover_process_settings=(
                None
                if handover_process_settings is None
                else dict(handover_process_settings)
            ),
            manifest=manifest,
            application_plan=application_plan,
            discovery=discovery,
            quantum=quantum,
            instruction_rate=instruction_rate,
        )
        quantum = native.boot_quantum
        if type(quantum) is not int or quantum < 1:
            native.close()
            raise RuntimeError("Native runtime returned an invalid board quantum")
        instance = cls.__new__(cls)
        try:
            instance._adopt_native(native, quantum, boot_capable=True)
        except BaseException:
            native.close()
            raise
        return instance

    @classmethod
    def open_camera(
        cls,
        *,
        body: str,
        firmware: str | None = None,
        settings: Mapping[str, str] | None = None,
        sd_card: Mapping[str, object] | None = None,
        sd_card_2: Mapping[str, object] | None = None,
        cfexpress_card: Mapping[str, object] | None = None,
        date: str | None = None,
        scene: str | PathLike[str] | None = None,
        picture: str | PathLike[str] | None = None,
        picture_ev: float | None = None,
        picture_focus: str | None = None,
        access_point: Mapping[str, object] | None = None,
        lens: str | PathLike[str] | None = None,
        engine: Literal["unicorn", "hypervisor"] | None = None,
        execution_policy: ExecutionPolicy | None = None,
        boot: Literal["stock", "sd-card", "autostart"] | None = None,
        hold: str | None = None,
        loader_image: Mapping[str, object] | None = None,
        flash_image: str | PathLike[str] | None = None,
        nand_image: str | PathLike[str] | None = None,
        firmware_files: Mapping[str, object] | None = None,
        application_plan: str | PathLike[str] | None = None,
        face_result_profile: Literal["empty", "box64x20", "box172x120"] | None = None,
        audio_input_profile: Literal["declared-silent-stereo-pcm48000"] | None = None,
        raw_readback_ticks: int | None = None,
        image_work_data_ticks: int | None = None,
        data_cache_checked: Sequence[Mapping[str, int]] = (),
        overlays: Sequence[str] = (),
        run_to_rec: bool | None = None,
        boot_cache: bool | None = None,
        snapshot: str | PathLike[str] | None = None,
    ) -> Self:
        """Open a camera through the shared builder.

        The arguments are the camera description the MCP server's
        `camera_open` and the command line's `--camera` take, under the same
        names (`catalog/schemas/emulator-camera.generated.schema.json`).
        `body` is a catalog body such as `xh2s`; `firmware` is a version such
        as `7.30`, a firmware identity, or `none`, and the body's newest
        firmware when omitted. The firmware's files come from its source
        record under FUJIMOD_FIRMWARE_LIBRARY, or the current directory when
        that is unset, unless `firmware_files` names `update` and `boot_rom`.
        `settings` names camera settings such as `{"language": "en"}`.
        `picture` is what the camera sees: `bars`, `none`, a `video:` or
        `fifo:` source, or the path of an uncompressed 24- or 32-bit BMP; the
        flat stand-in when omitted (`set_scene_picture` changes it later).
        `picture_ev` is its brightness in stops relative to the sensor model's
        reference, and `picture_focus` the lens position at which it is in
        focus (`N` lens units or `N%` of the travel); `set_scene_ev` and
        `set_scene_focus` change them later.
        `access_point` configures the virtual network of a modeled MT5931
        Wi-Fi endpoint, using the same mapping as `from_inputs`.
        `lens` is the path of a lens description for an EXR II body's
        X-mount, whose mount is empty when it is omitted, or of a catalog
        X-mount lens part for an XP5 body, which replaces the body's own lens.
        Each card (`sd_card`, `sd_card_2`, `cfexpress_card`) is a mapping of
        `present`, `write_protected` and one of `files` (card path to
        `{"source": path}` or `{"bytes": data}`), `directory` or `image`,
        plus the rare `layout`, `transfer_ticks` and `initialization_fault`.
        `boot` is `stock`, `sd-card` or `autostart`; `hold`, `loader_image`
        (`{"path": ..., "sha256": ...}`) and `flash_image` open the emulator
        layer with a stock boot. With `run_to_rec` false, or for a firmware
        that declares no REC readiness facts, the board is returned before its
        first instruction with the boot controls held: run it and call
        `release_holds` to finish the boot. `snapshot` restores a checkpoint
        file instead of booting. `data_cache_checked` lists physical RAM
        ranges (`{"address": ..., "size": ...}`) the processors' data-cache
        model follows, so a stale or dirty line read through the uncached
        alias is refused; it is slow, uses the Unicorn backend and never the
        boot cache, and applies to EXR II bodies. Relative paths resolve from
        the current directory.
        """
        request: dict[str, object] = {"body": cls._identifier(body, "body")}
        if firmware is not None:
            request["firmware"] = cls._identifier(firmware, "firmware")
        if settings is not None:
            if not isinstance(settings, Mapping) or any(
                type(key) is not str or type(value) is not str or not key or not value
                for key, value in settings.items()
            ):
                raise TypeError(
                    "settings must map nonempty setting names to nonempty value names"
                )
            request["settings"] = dict(settings)
        if access_point is not None:
            if not isinstance(access_point, Mapping):
                raise TypeError("access_point must be a mapping")
            request["access_point"] = dict(access_point)
        for slot, card in (
            ("sd_card", sd_card),
            ("sd_card_2", sd_card_2),
            ("cfexpress_card", cfexpress_card),
        ):
            if card is not None:
                request[slot] = cls._card(card, slot)
        for name, path in (
            ("scene", scene),
            ("flash_image", flash_image),
            ("nand_image", nand_image),
            ("application_plan", application_plan),
            ("snapshot", snapshot),
        ):
            if path is not None:
                request[name] = cls._input_path(path, name)
        for name, text in (
            ("date", date),
            ("engine", engine),
            ("execution_policy", execution_policy),
            ("boot", boot),
            ("hold", hold),
            ("face_result_profile", face_result_profile),
            ("audio_input_profile", audio_input_profile),
        ):
            if text is not None:
                if type(text) is not str:
                    raise TypeError(f"{name} must be a string")
                request[name] = text
        if picture is not None:
            if isinstance(picture, str):
                request["picture"] = picture
            elif isinstance(picture, PathLike):
                request["picture"] = cls._input_path(picture, "picture")
            else:
                raise TypeError("picture must be a string or a path")
        if picture_ev is not None:
            if type(picture_ev) not in (int, float) or not math.isfinite(picture_ev):
                raise TypeError("picture_ev must be a finite number of stops")
            request["picture_ev"] = float(picture_ev)
        if picture_focus is not None:
            if type(picture_focus) is not str:
                raise TypeError("picture_focus must be a string")
            request["picture_focus"] = picture_focus
        if lens is not None:
            request["lens"] = cls._input_path(lens, "lens")
        if loader_image is not None:
            if not isinstance(loader_image, Mapping) or set(loader_image) != {
                "path",
                "sha256",
            }:
                raise TypeError("loader_image must map path and sha256")
            request["loader_image"] = {
                "path": cls._input_path(
                    cast("str | PathLike[str]", loader_image["path"]), "loader_image"
                ),
                "sha256": loader_image["sha256"],
            }
        if firmware_files is not None:
            if not isinstance(firmware_files, Mapping) or not set(firmware_files) <= {
                "update",
                "boot_rom",
            }:
                raise TypeError("firmware_files must map update and boot_rom")
            request["firmware_files"] = {
                key: cls._input_path(cast("str | PathLike[str]", value), key)
                for key, value in firmware_files.items()
            }
        if isinstance(data_cache_checked, (str, bytes)) or not isinstance(
            data_cache_checked, Sequence
        ):
            raise TypeError("data_cache_checked must be a sequence of ranges")
        ranges: list[dict[str, int]] = []
        for item in data_cache_checked:
            if (
                not isinstance(item, Mapping)
                or set(item) != {"address", "size"}
                or any(type(value) is not int or value < 0 for value in item.values())
                or item["size"] < 1
            ):
                raise TypeError(
                    "data_cache_checked ranges map address and size to integers, size >= 1"
                )
            ranges.append({"address": item["address"], "size": item["size"]})
        if ranges:
            request["data_cache_checked"] = ranges
        if isinstance(overlays, (str, bytes)) or not isinstance(overlays, Sequence):
            raise TypeError("overlays must be a sequence of catalog overlay IDs")
        if any(type(overlay) is not str or not overlay for overlay in overlays):
            raise TypeError("overlays must be nonempty strings")
        if overlays:
            request["overlays"] = list(overlays)
        for name, flag in (("run_to_rec", run_to_rec), ("boot_cache", boot_cache)):
            if flag is not None:
                if type(flag) is not bool:
                    raise TypeError(f"{name} must be a bool")
                request[name] = flag
        for name, ticks in (
            ("raw_readback_ticks", raw_readback_ticks),
            ("image_work_data_ticks", image_work_data_ticks),
        ):
            if ticks is not None:
                if type(ticks) is not int or ticks < 1:
                    raise TypeError(f"{name} must be a positive int")
                request[name] = ticks
        native = _native.Board.open_camera(json.dumps(request))
        quantum = native.boot_quantum
        if type(quantum) is not int or quantum < 1:
            native.close()
            raise RuntimeError("Native builder returned an invalid board quantum")
        instance = cls.__new__(cls)
        try:
            instance._adopt_native(native, quantum, boot_capable=False)
        except BaseException:
            native.close()
            raise
        return instance

    def status(self) -> BootReport:
        """Return the builder's observation of the running session.

        The status is `rec` at the recording interface, `running` before
        then and `stopped` after a failure.
        """
        self._ensure_open()
        return _boot_report(json.loads(self._native.status()))

    def run_report(self) -> dict[str, object]:
        """Read board timing, observed boot milestones, and device costs."""
        self._ensure_open()
        return _json_object(json.loads(self._native.run_report()))

    def release_holds(self) -> None:
        """Release the boot controls held by a `run_to_rec=False` open.

        The held controls go back to their neutral positions and the controls
        the running firmware loads are connected. Calling this on a board
        opened at REC does nothing.
        """
        self._ensure_open()
        self._native.release_holds()

    def power_on(
        self,
        *,
        hold_controls: bool = False,
        fresh_card: bool = False,
        run_to_rec: bool = True,
    ) -> None:
        """Power the camera off and on again with its internal flash and SD card.

        The new session starts from the media the camera last had, so changes
        the firmware made to internal flash or the card survive. With
        `hold_controls` the catalog's SD-boot controls are held at power-on and
        the boot runs from the card; otherwise the firmware starts from
        internal flash with nothing held. `fresh_card` puts the boot source's
        files on a new card instead of keeping the one the camera had. With
        `run_to_rec` false the board stops before its first instruction with
        the boot holds applied; call `release_holds` after running it.
        """
        self._ensure_open()
        if type(hold_controls) is not bool:
            raise TypeError("hold_controls must be a bool")
        if type(fresh_card) is not bool:
            raise TypeError("fresh_card must be a bool")
        if type(run_to_rec) is not bool:
            raise TypeError("run_to_rec must be a bool")
        self._native.power_on(
            hold_controls=hold_controls,
            fresh_card=fresh_card,
            run_to_rec=run_to_rec,
        )
        quantum = self._native.boot_quantum
        if type(quantum) is not int or quantum < 1:
            raise RuntimeError("Native builder returned an invalid board quantum")
        self.quantum = quantum

    def _adopt_native(
        self, native: _native.Board, quantum: int, *, boot_capable: bool
    ) -> None:
        self._native = native
        self.quantum = quantum
        self._boot_capable = boot_capable
        self._closed = False
        self.cpus = tuple(
            Processor(self, core) for core in range(len(native.instructions))
        )
        self._session = Session(self)

    @staticmethod
    def _identifier(value: str, name: str) -> str:
        if (
            type(value) is not str
            or not value
            or len(value) > 128
            or not value[0].isascii()
            or not value[0].isalnum()
            or any(
                not character.isascii()
                or not (character.isalnum() or character in "-_.")
                for character in value
            )
            or value in (".", "..")
        ):
            raise ValueError(f"{name} must be a bounded identifier")
        return value

    @staticmethod
    def _card(card: Mapping[str, object], slot: str) -> dict[str, object]:
        if not isinstance(card, Mapping):
            raise TypeError(f"{slot} must be a mapping")
        selected = dict(card)
        files = selected.get("files")
        if files is not None:
            if not isinstance(files, Mapping):
                raise TypeError(f"{slot} files must map card paths to file entries")
            entries: dict[str, object] = {}
            for name, entry in files.items():
                if type(name) is not str or not name:
                    raise TypeError(f"{slot} files keys must be nonempty card paths")
                if not isinstance(entry, Mapping) or len(entry) != 1:
                    raise TypeError(
                        f"{slot} file {name} must be {{'source': path}} or {{'bytes': data}}"
                    )
                if "bytes" in entry:
                    data = entry["bytes"]
                    if not isinstance(data, (bytes, bytearray, memoryview)):
                        raise TypeError(f"{slot} file {name} bytes must be bytes")
                    entries[name] = {"bytes": base64.b64encode(bytes(data)).decode()}
                elif "source" in entry:
                    entries[name] = {
                        "source": Board._input_path(
                            cast("str | PathLike[str]", entry["source"]), name
                        )
                    }
                else:
                    raise TypeError(
                        f"{slot} file {name} must be {{'source': path}} or {{'bytes': data}}"
                    )
            selected["files"] = entries
        for name in ("directory", "image"):
            if selected.get(name) is not None:
                selected[name] = Board._input_path(
                    cast("str | PathLike[str]", selected[name]), f"{slot} {name}"
                )
        return selected

    @staticmethod
    def _input_path(value: str | PathLike[str], name: str) -> str:
        if not isinstance(value, (str, PathLike)):
            raise TypeError(f"{name} must be a filesystem path")
        path = fspath(value)
        if type(path) is not str or not path:
            raise ValueError(f"{name} must be a nonempty text path")
        return path

    def _ensure_open(self) -> None:
        if self._closed:
            raise RuntimeError("runtime is closed")

    @property
    def session(self) -> Session:
        """Typed external input and observation interface for this board.

        The facade shares this board's native owner. Closing the board also
        closes the session, and session methods reject calls after that point.
        """
        self._ensure_open()
        return self._session

    @property
    def closed(self) -> bool:
        """Whether :meth:`close` has released this board's native session."""
        return self._closed

    @property
    def execution_policy(self) -> ExecutionPolicy:
        """Current instruction-accounting policy for a graph-backed board."""
        self._ensure_open()
        policy = self._native.execution_policy()
        if policy not in ("exact", "interactive"):
            raise RuntimeError("Native board returned an unknown execution policy")
        return policy

    def set_execution_policy(self, policy: ExecutionPolicy) -> None:
        """Select instruction accounting for the next board execution.

        ``exact`` stops at requested instruction boundaries. ``interactive``
        permits backend-defined block-boundary overshoot. The board must be
        stopped before the policy can change.
        """
        self._ensure_open()
        if type(policy) is not str:
            raise TypeError("execution policy must be text")
        if policy not in ("exact", "interactive"):
            raise ValueError("execution policy must be 'exact' or 'interactive'")
        self._native.set_execution_policy(policy)

    def configure_aarch64_model(
        self, core: int, model: Mapping[str, object] | None = None
    ) -> dict[str, object]:
        """Select an explicit A53 cache/control model before any guest executes.

        Requires Exact AArch64 EL1 execution. The reference configuration uses
        32 KiB instruction/data L1 caches and a 1 MiB unified L2, with 64-byte
        lines. These are virtual inputs, not measurements of a camera. Supply a
        model to select other supported geometry. The returned configuration is
        suitable for recording alongside run inputs. Checkpoints retain it and
        its register state; changing to Interactive is refused.
        """
        self._ensure_open()
        encoded = None if model is None else json.dumps(dict(model))
        return _json_object(
            json.loads(self._native.configure_aarch64_model(core, encoded))
        )

    @property
    def native(self) -> _native.Board:
        self._ensure_open()
        return self._native

    @property
    def instructions(self) -> int:
        self._ensure_open()
        return sum(self._native.instructions)

    @property
    def virtual_ticks(self) -> int:
        self._ensure_open()
        return self._native.now

    @property
    def quiescent(self) -> bool:
        self._ensure_open()
        return self._native.quiescent

    @property
    def failure(self) -> dict[str, object] | None:
        self._ensure_open()
        failure = json.loads(self._native.failure())
        if failure is None:
            return None
        if isinstance(failure, str):
            return {"message": failure}
        return _json_object(failure)

    def run(
        self,
        limit: int = 100000,
        *,
        pause_after: int | None = None,
        pause_at_tick: int | None = None,
        store_watches: list[tuple[int, int]] | None = None,
        device_watches: list[str] | None = None,
        contact_watch: bool = False,
    ) -> bool:
        """Run within instruction and optional pause limits.

        ``store_watches`` contains half-open physical address ranges;
        ``device_watches`` contains nodes in the selected device graph;
        ``contact_watch`` ends the run after the host contact queue changes.
        Watches apply only to this call. Return whether a watched store or
        device publication ended the continuation, including at the current tick.
        """
        self._ensure_open()
        if type(limit) is not int or limit < 0:
            raise ValueError("instruction limit must be a nonnegative integer")
        for name, value in (
            ("pause_after", pause_after),
            ("pause_at_tick", pause_at_tick),
        ):
            if value is not None and (type(value) is not int or value < 0):
                raise ValueError(f"{name} must be a nonnegative integer or None")
        # Stores name half-open canonical physical ranges. Device names are
        # nodes in the resolved graph. Watches last only for this host call.
        return self._native.run(
            limit,
            self.quantum,
            pause_after,
            pause_at_tick,
            store_watches,
            device_watches,
            contact_watch,
        )

    def run_until(self, tick: int) -> None:
        """Advance to an absolute guest tick."""
        self._ensure_open()
        if type(tick) is not int or tick < 0:
            raise ValueError("tick must be a nonnegative integer")
        self._native.run_until(tick, self.quantum)

    def boot_to_rec(self, instruction_limit: int = 2_000_000_000) -> BootReport:
        """Boot a catalog runtime through first start and return its report."""
        self._ensure_open()
        if not self._boot_capable:
            raise RuntimeError("boot_to_rec requires a board created by from_inputs")
        if type(instruction_limit) is not int or instruction_limit < 1:
            raise ValueError("instruction_limit must be a positive integer")
        return _boot_report(json.loads(self._native.boot_to_rec(instruction_limit)))

    def read_memory(self, address: int, size: int, cpu_id: int = 0) -> bytes:
        """Read a processor's virtual address space."""
        self._ensure_open()
        self._validate_range(address, size)
        self._validate_cpu(cpu_id)
        return self._native.mem_read(cpu_id, address, size)

    def write_memory(self, address: int, data: Buffer, cpu_id: int = 0) -> None:
        """Write a processor's virtual address space."""
        self._ensure_open()
        payload = bytes(data)
        self._validate_range(address, len(payload))
        self._validate_cpu(cpu_id)
        self._native.mem_write(cpu_id, address, payload)

    def read_physical(self, address: int, size: int) -> bytes:
        """Read canonical physical memory."""
        self._ensure_open()
        self._validate_range(address, size)
        return self._native.physical_read(address, size)

    def inspect_physical(self, address: int, size: int) -> bytes:
        """Read canonical physical memory that an active wait observes but does
        not depend on: stores to it do not end the wait."""
        self._ensure_open()
        self._validate_range(address, size)
        return self._native.physical_inspect(address, size)

    def read_physical_many(
        self, ranges: Sequence[tuple[int, int]]
    ) -> tuple[bytes, ...]:
        """Read bounded physical memory spans at one stopped execution point."""
        self._ensure_open()
        if isinstance(ranges, (str, bytes, bytearray)) or not isinstance(
            ranges, Sequence
        ):
            raise TypeError("ranges must be a sequence of (address, size) pairs")
        if len(ranges) > 4096:
            raise ValueError("at most 4096 physical memory ranges are supported")
        checked: list[tuple[int, int]] = []
        for row in ranges:
            if (
                not isinstance(row, Sequence)
                or isinstance(row, (str, bytes, bytearray))
                or len(row) != 2
            ):
                raise TypeError(
                    "each physical memory range must be an (address, size) pair"
                )
            address, size = row
            self._validate_range(address, size)
            checked.append((address, size))
        return tuple(self._native.physical_read_many(checked))

    def write_physical(self, address: int, data: Buffer) -> None:
        """Write canonical physical memory."""
        self._ensure_open()
        payload = bytes(data)
        self._validate_range(address, len(payload))
        self._native.physical_write(address, payload)

    def state(self) -> BoardState:
        """Return the current diagnostic and complete modeled state."""
        self._ensure_open()
        return BoardState(
            _json_object(json.loads(self._native.state())),
            self._native.complete_state(),
        )

    def complete_state_json(self) -> dict[str, object]:
        """Return the complete modeled state as direct JSON."""
        self._ensure_open()
        return _json_object(json.loads(self._native.complete_state().json()))

    def checkpoint(
        self, previous: _native.Checkpoint | None = None
    ) -> _native.Checkpoint:
        """Capture a checkpoint, optionally reusing a previous checkpoint."""
        self._ensure_open()
        return self._native.checkpoint(previous)

    def restore_checkpoint(self, saved: _native.Checkpoint) -> None:
        """Restore an in-memory or portable checkpoint for this board."""
        self._ensure_open()
        self._native.restore_checkpoint(saved)

    def close(self) -> None:
        """Release the native board; repeated calls are safe."""
        if self._closed:
            return
        _perf.detach_board(self)
        self._native.close()
        self._closed = True

    def __enter__(self) -> Self:
        self._ensure_open()
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()

    @staticmethod
    def _validate_range(address: int, size: int) -> None:
        if type(address) is not int or not 0 <= address < 1 << 64:
            raise ValueError("address must be an unsigned 64-bit integer")
        if type(size) is not int or not 0 <= size < 1 << 64:
            raise ValueError("size must be an unsigned 64-bit integer")
        if address + size > 1 << 64:
            raise ValueError("address range exceeds the 64-bit address space")

    def _validate_cpu(self, cpu_id: int) -> None:
        if type(cpu_id) is not int or not 0 <= cpu_id < len(self.cpus):
            raise ValueError("cpu_id must identify a processor on this board")


def make_board(
    definition: Definition | Xp4Definition, assets: Mapping[str, Buffer]
) -> Board:
    """Construct a board from resolved facts and matching asset bytes."""
    return Board(definition, assets)


class NativeBoardOwner(Protocol):
    """Any board object that owns one native emulator board."""

    @property
    def native(self) -> _native.Board: ...


class Session:
    """Typed external inputs and passive observations for a native board.

    Obtain a facade from ``board.session``. It does not own a second native
    runtime: closing the board invalidates every session operation.
    """

    def __init__(self, board: NativeBoardOwner) -> None:
        if not isinstance(board.native, _native.Board):
            raise TypeError("board must own a native emulator board")
        self._board_ref: weakref.ReferenceType[NativeBoardOwner] = weakref.ref(board)

    def _native_board(self) -> _native.Board:
        board = self._board_ref()
        if board is None:
            raise RuntimeError("board no longer exists")
        return board.native

    def adc_samples(self, node: str) -> tuple[int, ...]:
        """Return the current externally supplied ADC sample channels."""
        return tuple(self._native_board().adc_samples(self._node(node)))

    def xp5_gpio_input(self, port: int, pin: int, high: bool) -> None:
        """Drive a physical input pad on an XP5 board."""
        if type(port) is not int or type(pin) is not int or type(high) is not bool:
            raise TypeError(
                "XP5 GPIO input needs an integer port/pin and boolean level"
            )
        self._native_board().xp5_gpio_input(port, pin, high)

    def xp5_gpio_level(self, port: int, pin: int) -> bool:
        """Observe a physical input pad on an XP5 board."""
        if type(port) is not int or type(pin) is not int:
            raise TypeError("XP5 GPIO input needs an integer port and pin")
        return self._native_board().xp5_gpio_level(port, pin)

    def power_controller_registers(self) -> dict[int, int]:
        """The XP5 power controller's registers by index, as last written.

        Readable while the supply is off. A board whose catalog declares no wake
        alarm does not power cycle and raises.
        """
        return self._native_board().xp5_power_controller_registers()

    def power_supply(self) -> str:
        """The XP5 supply: "on", "off" (waiting for the wake alarm) or "wake".

        A run reaching the wake time rebuilds the board in place with fresh
        processors, the retained power controller registers, flash and SD
        cards. The physical inputs (`xp5_gpio_input`, `xp5_key`, ...) follow
        the rebuilt board; nothing the host held about the old one stays valid.
        """
        return self._native_board().xp5_power_supply()

    def xp5_key(self, at_ns: int, key: str, pressed: bool) -> None:
        """Queue a declared key-model edge at an absolute guest nanosecond."""
        if (
            type(at_ns) is not int
            or not 0 <= at_ns < 1 << 64
            or type(pressed) is not bool
        ):
            raise TypeError(
                "XP5 key edge needs an unsigned time and boolean pressed state"
            )
        if not isinstance(key, str) or not key:
            raise TypeError("XP5 key must have a name")
        self._native_board().xp5_key(at_ns, key, pressed)

    def xp5_install_mod(
        self, build: str | PathLike[str], firmware_id: str, firmware_sha256: str
    ) -> dict[str, object]:
        """Install a built emulator mod between run slices and return the loader's report.

        The build is a `manifest.json` or the directory holding one, built for the firmware
        the caller names; every hook site's stock word is checked in guest RAM. Before the
        load-ready word holds its value nothing is written. The hook words are attached all or
        none; a refused attach leaves the payload in its reservations.
        """
        if not isinstance(firmware_id, str) or not firmware_id:
            raise TypeError("XP5 mod install needs a firmware id")
        if not isinstance(firmware_sha256, str) or len(firmware_sha256) != 64:
            raise TypeError("XP5 mod install needs the firmware's SHA-256")
        return cast(
            "dict[str, object]",
            json.loads(
                self._native_board().xp5_install_mod(
                    fspath(build), firmware_id, firmware_sha256
                )
            ),
        )

    def xp5_set_position(self, at_ns: int, dial: str, position: str) -> None:
        """Queue a latched dial or switch position at an absolute guest nanosecond."""
        if type(at_ns) is not int or not 0 <= at_ns < 1 << 64:
            raise TypeError("XP5 position change needs an unsigned time")
        if (
            not isinstance(dial, str)
            or not dial
            or not isinstance(position, str)
            or not position
        ):
            raise TypeError("XP5 position change needs a dial name and a position name")
        self._native_board().xp5_set_position(at_ns, dial, position)

    def set_adc_samples(self, node: str, samples: Sequence[int]) -> None:
        """Replace the ADC channels with unsigned 16-bit sample values."""
        if isinstance(samples, (str, bytes, bytearray)) or not isinstance(
            samples, Sequence
        ):
            raise TypeError("samples must be a sequence of unsigned 16-bit integers")
        values = tuple(samples)
        if any(type(value) is not int or not 0 <= value <= 0xFFFF for value in values):
            raise ValueError("ADC samples must be unsigned 16-bit integers")
        self._native_board().set_adc_samples(self._node(node), list(values))

    def gravity_g(self, node: str) -> tuple[float, float, float]:
        """Return the external gravity input at an attached accelerometer."""
        x, y, z = self._native_board().gravity_g(self._node(node))
        return x, y, z

    def set_gravity_g(self, node: str, gravity: Sequence[float]) -> None:
        """Replace the accelerometer's external gravity vector in sensor axes."""
        if isinstance(gravity, (str, bytes, bytearray)) or not isinstance(
            gravity, Sequence
        ):
            raise TypeError("gravity must be a sequence of three finite numbers")
        values = tuple(gravity)
        if len(values) != 3:
            raise ValueError("gravity must contain three components")
        if any(
            isinstance(value, bool)
            or not isinstance(value, (int, float))
            or not math.isfinite(value)
            for value in values
        ):
            raise ValueError("gravity components must be finite numbers")
        self._native_board().set_gravity_g(
            self._node(node), [float(value) for value in values]
        )

    def input_graph(self) -> dict[str, object]:
        """Return input-capable nodes and their checked graph mappings."""
        return _json_object(json.loads(self._native_board().input_graph()))

    def input_level(self, name: str, high: bool) -> None:
        """Drive a named logical input high or low."""
        if type(high) is not bool:
            raise TypeError("high must be a bool")
        self._native_board().input_level(self._node(name), high)

    def inputs_changed(self, node: str) -> None:
        """Notify a device after a caller-owned external input changes."""
        self._native_board().inputs_changed(self._node(node))

    def gpio_input(self, name: str, port: int, pin: int, high: bool) -> None:
        """Drive one externally owned GPIO input pad."""
        self._native_board().gpio_input(
            self._node(name),
            self._byte(port, "port"),
            self._byte(pin, "pin"),
            self._bool(high),
        )

    def gpio_input_levels(self, name: str) -> tuple[int, ...]:
        """Return the 16 input-level bitmaps for a GPIO node."""
        return tuple(self._native_board().gpio_input_levels(self._node(name)))

    def gpio_level(self, name: str, port: int, pin: int) -> bool:
        """Read the resolved level at one modeled GPIO pad."""
        return self._native_board().gpio_level(
            self._node(name), self._byte(port, "port"), self._byte(pin, "pin")
        )

    def gpio_pad_state(self, name: str, port: int, pin: int) -> dict[str, object]:
        """Return the modeled electrical state for one GPIO pad."""
        state = self._native_board().gpio_pad_state(
            self._node(name), self._byte(port, "port"), self._byte(pin, "pin")
        )
        return _json_object(json.loads(state))

    def detach_lens(self) -> None:
        """Take the lens off the body's mount while the body runs."""
        self._native_board().detach_lens()

    def attach_lens(self, part: str | PathLike[str]) -> None:
        """Fit the catalog X-mount lens part at `part` (its folder or part.json) on the
        empty mount."""
        path = Path(part)
        if path.is_dir():
            path = path / "part.json"
        self._native_board().attach_lens(path.read_text())

    def controls_connected(self) -> bool:
        """Return whether physical-control inputs are configured."""
        return self._native_board().controls_connected()

    def control_state(self) -> dict[str, object]:
        """Return available controls, current positions and queued transitions."""
        return _json_object(json.loads(self._native_board().control_state()))

    def contact_driver_spec(self) -> dict[str, object]:
        """Return the installed contact driver's exact specification."""
        return _json_object(json.loads(self._native_board().contact_driver_spec()))

    def control_wiring(self) -> dict[str, object]:
        """Return the installed switch panel's wiring and initial positions."""
        return _json_object(json.loads(self._native_board().control_wiring()))

    def card_state(self, node: str) -> dict[str, object]:
        """Return the modeled SD card's contacts, capacity and faults."""
        return _json_object(
            json.loads(self._native_board().card_state(self._node(node)))
        )

    def set_position(self, control_id: str, position: str) -> None:
        """Set a named physical control to one of its declared positions."""
        self._native_board().set_position(
            self._control(control_id), self._position(position)
        )

    def press(self, control_id: str, *, stage: str | None = None) -> None:
        """Queue a checked physical press, optionally to a named stage."""
        if stage is not None:
            stage = self._position(stage)
        self._native_board().contact_input(self._control(control_id), stage, False)

    def release(self, control_id: str) -> None:
        """Queue a checked release after any pending physical stages."""
        self._native_board().contact_input(self._control(control_id), None, True)

    def rotate(self, control_id: str, steps: int) -> None:
        """Rotate an encoder by a signed number of logical detents."""
        if type(steps) is not int or not -(1 << 31) <= steps < (1 << 31):
            raise ValueError("steps must be a signed 32-bit integer")
        self._native_board().rotate_control(self._control(control_id), steps)

    def scanout_state(self, node: str) -> dict[str, object]:
        """Return passive display-pipe register and format metadata."""
        return _json_object(
            json.loads(self._native_board().scanout_state(self._node(node)))
        )

    def scanout(
        self,
        node: str,
        instance: int = 0,
        *,
        pixels: bool = True,
        diagnostic_hashes: bool = False,
        main: bool = False,
    ) -> ScanoutFrame | None:
        """Read one modeled display pipe without advancing guest time.

        ``pixels=False`` returns register and source-byte observations without
        converting them to RGB. Set ``main=True`` to select the pipe's main
        scanout path.
        """
        instance = self._instance(instance)
        pixels = self._bool(pixels)
        diagnostic_hashes = self._bool(diagnostic_hashes)
        main = self._bool(main)
        native = self._native_board()
        result = (
            native.scanout_main(self._node(node), instance, pixels, diagnostic_hashes)
            if main
            else native.scanout(self._node(node), instance, pixels, diagnostic_hashes)
        )
        if result is None:
            return None
        raw, rgb, state, width, height = result
        return ScanoutFrame(
            raw=raw,
            rgb=rgb,
            state=_json_object(json.loads(state)),
            width=width,
            height=height,
        )

    def screenshot(self) -> bytes:
        """Return a PNG screenshot for a catalog runtime after it has a frame."""
        return self._native_board().screenshot()

    def set_image_rgb(self, name: str, width: int, height: int, rgb: Buffer) -> None:
        """Replace a named external RGB image without advancing guest time."""
        if type(width) is not int or not 1 <= width <= sys.maxsize:
            raise ValueError("width must be a positive host-sized integer")
        if type(height) is not int or not 1 <= height <= sys.maxsize:
            raise ValueError("height must be a positive host-sized integer")
        payload = bytes(rgb)
        if len(payload) != width * height * 3:
            raise ValueError("RGB input must contain exactly width * height * 3 bytes")
        self._native_board().image_rgb(self._node(name), width, height, payload)

    def set_sensor_raw16(
        self, name: str, width: int, height: int, raw16: Buffer
    ) -> None:
        """Replace one sensor input with a little-endian U16 RAW raster."""
        if type(width) is not int or not 1 <= width <= sys.maxsize:
            raise ValueError("width must be a positive host-sized integer")
        if type(height) is not int or not 1 <= height <= sys.maxsize:
            raise ValueError("height must be a positive host-sized integer")
        payload = bytes(raw16)
        if len(payload) != width * height * 2:
            raise ValueError(
                "RAW input must contain exactly width * height U16 samples"
            )
        self._native_board().sensor_raw16(self._node(name), width, height, payload)

    def frame_state(self, node: str) -> dict[str, object]:
        """Return the current state of a clocked frame source."""
        return _json_object(
            json.loads(self._native_board().frame_state(self._node(node)))
        )

    @staticmethod
    def _node(value: str) -> str:
        if type(value) is not str or not value:
            raise ValueError("node name must be nonempty text")
        return value

    @staticmethod
    def _control(value: str) -> str:
        if type(value) is not str or not value:
            raise ValueError("control id must be nonempty text")
        return value

    @staticmethod
    def _position(value: str) -> str:
        if type(value) is not str or not value:
            raise ValueError("control position must be nonempty text")
        return value

    @staticmethod
    def _byte(value: int, name: str) -> int:
        if type(value) is not int or not 0 <= value <= 0xFF:
            raise ValueError(f"{name} must be an unsigned 8-bit integer")
        return value

    @staticmethod
    def _instance(value: int) -> int:
        if type(value) is not int or not 0 <= value <= sys.maxsize:
            raise ValueError("instance must be a nonnegative host-sized integer")
        return value

    @staticmethod
    def _bool(value: bool) -> bool:
        if type(value) is not bool:
            raise TypeError("value must be a bool")
        return value
