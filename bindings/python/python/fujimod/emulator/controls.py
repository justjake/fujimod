"""Compile catalog physical controls for a session definition."""

from __future__ import annotations

import json
from collections.abc import Mapping
from typing import cast

from fujimod._native import emulator as _native


def _plain(value: object) -> object:
    if isinstance(value, Mapping):
        return {key: _plain(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [_plain(item) for item in value]
    return value


def _document(result: object) -> dict[str, object]:
    if type(result) is not str:
        raise RuntimeError("Native control compilation must return JSON text")
    value = json.loads(result)
    if not isinstance(value, dict) or not all(isinstance(key, str) for key in value):
        raise RuntimeError("Native control compilation must return a JSON object")
    return cast(dict[str, object], value)


def compile_controls(
    selection: Mapping[str, object],
    definition: Mapping[str, object],
    calibration: bytes | bytearray | memoryview | None = None,
    *,
    ticks_per_second: int = 12_000_000,
) -> dict[str, object]:
    """Compile a selection's catalog panel and contact driver for a device definition.

    ``selection`` is a resolved reference selection and ``definition`` is the
    session definition whose ``devices`` and ``execution`` the panel targets.
    ``calibration`` is the firmware configuration image that parameterizes ADC
    windows, or ``None`` before the firmware has loaded one.
    """
    if not isinstance(selection, Mapping) or not isinstance(definition, Mapping):
        raise TypeError(
            "control compilation requires selection and definition mappings"
        )
    if type(ticks_per_second) is not int or ticks_per_second < 1:
        raise ValueError("controls require a positive tick frequency")
    if calibration is not None and not isinstance(
        calibration, (bytes, bytearray, memoryview)
    ):
        raise TypeError("control calibration must be bytes or None")
    result = _native.compile_controls(
        json.dumps(_plain(selection), separators=(",", ":")),
        json.dumps(_plain(definition), separators=(",", ":")),
        None if calibration is None else bytes(calibration),
        ticks_per_second,
    )
    return _document(result)


__all__ = ["compile_controls"]
