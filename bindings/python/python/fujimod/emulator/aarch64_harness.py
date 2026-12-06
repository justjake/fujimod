"""Explicit AArch64 preparation for checked, device-free routine execution."""

from __future__ import annotations

import bisect
import hashlib
import json
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from typing import Self, TypedDict, cast

from fujimod._native import emulator as _native

from .board import make_board
from .definition import Asset, Definition, Image
from .driver_harness import _intersect, _merge

Span = tuple[int, bytes]
Range = tuple[int, int]
# Written spans a reusable caller keeps for reset(); past it, it is not reset.
_RESET_WRITES = 1 << 16


class Observation(TypedDict):
    registers: dict[str, int]
    pc: int


class StubHit(TypedDict):
    address: int
    arguments: list[int]
    vector_arguments: list[int]
    returns: int
    reads: list[dict[str, int]]
    writes: list[dict[str, int]]


class HarnessResult(TypedDict):
    returned: bool
    return_value: int
    registers: dict[str, int]
    instructions: int
    failure: str | None
    images: list[dict[str, object]]
    device_transactions: list[dict[str, object]]
    device_transactions_omitted: int
    devices: dict[str, object]
    device_assets: list[dict[str, object]]
    execution: dict[str, object]
    ram_fixture: list[dict[str, int]]
    allowed_code: list[list[int]]
    code: list[dict[str, int]]
    patches: list[dict[str, int]]
    stubs: list[dict[str, object]]
    stores: list[dict[str, int]]
    caller: dict[str, object]
    observations: list[Observation]
    observers: list[dict[str, object]]
    stopped_at: int
    stops: list[dict[str, object]]
    stub_hits: list[StubHit]
    system_read_model_values: list[list[str | int]]
    system_read_observations: list[dict[str, object]]
    system_writes: list[dict[str, object]]
    virtual_ticks: int


def _json_object(value: object) -> dict[str, object]:
    if not isinstance(value, dict):
        raise TypeError("Native AArch64 result must be a JSON object")
    return cast(dict[str, object], value)


def _range(begin: int, end: int) -> Range:
    if type(begin) is not int or type(end) is not int or not 0 <= begin < end < 1 << 64:
        raise ValueError("Expected an ordered unsigned 64-bit address range")
    return begin, end


def _word(value: int) -> int:
    if type(value) is not int or not 0 <= value < 1 << 64:
        raise ValueError("Expected an unsigned 64-bit register value")
    return value


def _receipt(address: int, size: int) -> dict[str, int]:
    return {
        "address": address,
        "size": size,
    }


def _contains(ranges: Iterable[Range], address: int, size: int) -> bool:
    return any(a <= address and address + size <= b for a, b in ranges)


def _page_span(begin: int, end: int) -> Range:
    """``[begin, end)`` widened to whole 16 KiB RAM pages."""
    return begin & ~0x3FFF, (end + 0x3FFF) & ~0x3FFF


class _Spans:
    """Sorted, pairwise disjoint ranges with logarithmic lookups."""

    def __init__(self, ranges: Iterable[Range] = ()) -> None:
        self.ranges = sorted(ranges)
        self.starts = [a for a, _ in self.ranges]

    def holding(self, address: int, size: int) -> Range | None:
        """The one range that holds ``[address, address + size)``, if any."""
        index = bisect.bisect_right(self.starts, address) - 1
        if index >= 0 and address + size <= self.ranges[index][1]:
            return self.ranges[index]
        return None

    def overlaps(self, begin: int, end: int) -> bool:
        """Whether any range overlaps ``[begin, end)``: only the last range
        that starts before ``end`` can, since the ranges are disjoint."""
        index = bisect.bisect_left(self.starts, end) - 1
        return index >= 0 and self.ranges[index][1] > begin

    def insert(self, span: Range) -> None:
        index = bisect.bisect_left(self.ranges, span)
        self.ranges.insert(index, span)
        self.starts.insert(index, span[0])


def _difference(ranges: Iterable[Range], holes: _Spans) -> list[Range]:
    """The parts of ``ranges`` outside every one of the disjoint ``holes``,
    merged, as ``_subtract`` gives them."""
    result = []
    for lo, hi in ranges:
        index = max(bisect.bisect_right(holes.starts, lo) - 1, 0)
        cursor = lo
        while index < len(holes.ranges) and holes.ranges[index][0] < hi:
            hole_lo, hole_hi = holes.ranges[index]
            if hole_hi > cursor:
                if hole_lo > cursor:
                    result.append((cursor, hole_lo))
                cursor = hole_hi
            index += 1
        if cursor < hi:
            result.append((cursor, hi))
    return _merge(result)


@dataclass(frozen=True)
class Aarch64Image:
    name: str
    address: int
    data: bytes
    executable: bool = True

    def __post_init__(self) -> None:
        if type(self.executable) is not bool:
            raise ValueError("Executable declaration must be a bool")
        if not isinstance(self.data, bytes) or not self.data:
            raise ValueError("Image requires immutable nonempty bytes")
        Asset(self.name, len(self.data))
        _range(self.address, self.address + len(self.data))


@dataclass(frozen=True)
class Aarch64Asset:
    """Named bytes a device definition consumes, such as a flash image."""

    name: str
    data: bytes

    def __post_init__(self) -> None:
        if not isinstance(self.data, bytes) or not self.data:
            raise ValueError("Device asset requires immutable nonempty bytes")
        Asset(self.name, len(self.data))


@dataclass(frozen=True)
class Aarch64Devices:
    """A declared native device set and the windows a routine may reach.

    ``definition`` is the native board's device definition, such as an
    ``xp5`` set naming its windows, flash part and storage asset. ``windows``
    are identity-mapped MMIO spans whose loads and stores dispatch through
    that strict bus; every other device address refuses before execution.
    ``assets`` supplies each asset the definition names.
    """

    definition: Mapping[str, object]
    windows: tuple[Range, ...]
    assets: tuple[Aarch64Asset, ...] = ()

    def __post_init__(self) -> None:
        if not isinstance(self.definition, Mapping) or self.definition.get("kind") in (
            None,
            "none",
        ):
            raise ValueError("Device set requires a native device definition kind")
        if not self.windows:
            raise ValueError("Device set requires at least one routine window")
        spans = sorted(_range(*w) for w in self.windows)
        if any(a[1] > b[0] for a, b in zip(spans, spans[1:], strict=False)):
            raise ValueError("Device windows overlap")
        if len({a.name for a in self.assets}) != len(self.assets):
            raise ValueError("Choose distinct device asset names")


@dataclass(frozen=True)
class Aarch64Inputs:
    images: tuple[Aarch64Image, ...]
    stack: Range
    stack_pointer: int
    return_address: int
    scratch: Range
    identity: Mapping[str, object] | None = None
    devices: Aarch64Devices | None = None

    def __post_init__(self) -> None:
        if not self.images or len({i.name for i in self.images}) != len(self.images):
            raise ValueError("Choose distinct AArch64 image names")
        if self.devices is not None:
            if not isinstance(self.devices, Aarch64Devices):
                raise TypeError("AArch64 devices require Aarch64Devices")
            if {a.name for a in self.devices.assets} & {i.name for i in self.images}:
                raise ValueError("Device asset names collide with image names")
        _range(*self.stack)
        _range(*self.scratch)
        _word(self.stack_pointer)
        _range(self.return_address, self.return_address + 4)
        if (
            self.stack_pointer & 15
            or not self.stack[0] < self.stack_pointer < self.stack[1]
        ):
            raise ValueError(
                "AArch64 stack requires 16-byte alignment inside its reservation"
            )
        if self.return_address & 3:
            raise ValueError("AArch64 return address requires 4-byte alignment")
        spans = sorted(
            [self.stack, self.scratch, (self.return_address, self.return_address + 4)]
            + [(i.address, i.address + len(i.data)) for i in self.images]
            + list(self.devices.windows if self.devices else ())
        )
        if any(a[1] > b[0] for a, b in zip(spans, spans[1:], strict=False)):
            raise ValueError("AArch64 images and caller reservations overlap")


class StubContext:
    """Argument snapshot and declared read/write effects for one substitution."""

    def __init__(self, arguments: list[int], snapshots: list[Span]) -> None:
        self._arguments, self._snapshots = arguments, snapshots
        self.writes: list[Span] = []

    def arg(self, index: int) -> int:
        if type(index) is not int or not 0 <= index < 8:
            raise ValueError("Stub argument index must be 0..7")
        return self._arguments[index]

    def read(self, address: int, size: int) -> bytes:
        _range(address, address + size)
        for base, data in self._snapshots:
            if base <= address and address + size <= base + len(data):
                return data[address - base : address - base + size]
        raise ValueError("Stub read requires a declared argument-relative snapshot")

    def u32(self, address: int) -> int:
        return int.from_bytes(self.read(address, 4), "little")

    def write(self, address: int, data: bytes) -> None:
        data = bytes(data)
        _range(address, address + len(data))
        self.writes.append((address, data))


class Aarch64DriverHarness:
    """Checked integer routines with fixed-return callee substitutions.

    Memory is sparse, flat, and explicit. Page padding is never readable or
    writable guest input. Device access exists only through an explicit
    ``Aarch64Inputs.devices`` set and its declared windows. No reset, MMU,
    cache or boot state is inferred. Unknown instruction families stop before
    execution.

    A caller created with ``reusable=True`` can be :meth:`reset` to start
    again with another RAM fixture that needs the same RAM pages, instead of
    creating a fresh caller for each call.
    """

    DEFAULT_TRANSLATION_CACHE_SIZE_BYTES = 2 << 20

    def __init__(
        self,
        inputs: Aarch64Inputs,
        *,
        ram_fixture: Iterable[Span],
        patches: Iterable[Span] = (),
        quantum: int = 1000,
        interrupts: Mapping[str, object] | None = None,
        reusable: bool = False,
        translation_cache_size_bytes: int | None = None,
    ) -> None:
        if not isinstance(inputs, Aarch64Inputs):
            raise TypeError("AArch64 caller requires Aarch64Inputs")
        if type(reusable) is not bool:
            raise TypeError("Reusable declaration must be a bool")
        if reusable and (inputs.devices is not None or interrupts is not None):
            raise ValueError("A reusable caller declares no devices or interrupts")
        if interrupts is not None and not isinstance(interrupts, Mapping):
            raise TypeError("Interrupts must be a mapping with a 'kind' discriminator")
        if interrupts is not None and inputs.devices is not None:
            raise ValueError("Interrupts apply only to a caller without a device set")
        if type(quantum) is not int or quantum < 1:
            raise ValueError("Quantum must be positive")
        if translation_cache_size_bytes is not None and (
            type(translation_cache_size_bytes) is not int
            or not (1 << 20) <= translation_cache_size_bytes < (1 << 32)
        ):
            raise ValueError(
                "translation_cache_size_bytes must be an integer between 1 MiB and 4 GiB"
            )
        self.inputs, self.quantum = inputs, quantum
        self._fixture = [(a, bytes(data)) for a, data in ram_fixture]
        self._patches = [(a, bytes(data)) for a, data in patches]
        self._stubs: list[dict[str, object]] = []
        self._stops: list[dict[str, object]] = []
        self._observers: list[dict[str, object]] = []
        self._stub_addresses: set[int] = set()
        self._stop_addresses: set[int] = set()
        self._observer_addresses: set[int] = set()
        self._handlers: dict[int, Callable[[StubContext], int]] = {}
        self._allocations: list[Span] = []
        self._alloc_next = inputs.scratch[0]
        self._closed = False
        self._failed = False
        self._image_ranges = [
            (i.address, i.address + len(i.data)) for i in inputs.images
        ]
        # Aarch64Inputs refuses overlapping images, so one lookup finds the
        # only image that can hold an address.
        self._image_spans = _Spans(self._image_ranges)
        self._reserved_pages = _merge([
            _page_span(a, b)
            for a, b in [
                *self._image_ranges,
                inputs.stack,
                inputs.scratch,
                (inputs.return_address, inputs.return_address + 4),
            ]
        ])
        self._fixture_ranges(self._fixture)
        for address, data in self._patches:
            _range(address, address + len(data))
            if (
                address & 3
                or len(data) & 3
                or not _contains(self._image_ranges, address, len(data))
            ):
                raise ValueError(
                    "Code patch requires aligned words within a declared image"
                )
        pages = list(self.pages_for(self._fixture))
        self._ram_pages = tuple(pages)
        devices = inputs.devices
        windows = list(devices.windows) if devices else []
        if any(a < d and c < b for a, b in pages for c, d in windows):
            raise ValueError("Device windows overlap RAM pages")
        assets = {image.name: image.data for image in inputs.images}
        device_assets = devices.assets if devices else ()
        assets.update((asset.name, asset.data) for asset in device_assets)
        definition = Definition(
            execution={
                "processors": [
                    {
                        "model": "armv8a",
                        "released": True,
                        "mprofile": None,
                        "rprofile": None,
                        "registers": [
                            ["Pstate", 0x3C5],
                            [
                                {
                                    "Arm64System": {
                                        "op0": 3,
                                        "op1": 0,
                                        "crn": 1,
                                        "crm": 0,
                                        "op2": 2,
                                    }
                                },
                                3 << 20,
                            ],
                        ],
                    }
                ],
                "ram": [{"base": a, "size": b - a} for a, b in pages],
                "mappings": [
                    {
                        "core": 0,
                        "address": a,
                        "physical": a,
                        "size": b - a,
                        "permissions": 7,
                    }
                    for a, b in pages
                ],
                "dma_mappings": [
                    {"address": a, "physical": a, "size": b - a, "permissions": 3}
                    for a, b in pages
                ],
                "peripherals": [
                    {"core": 0, "address": a, "physical": a, "size": b - a}
                    for a, b in windows
                ],
                "decoders": [],
                "instructions_per_tick": [1, 1],
            },
            devices=(
                dict(devices.definition)
                if devices
                else {"kind": "none"}
                if interrupts is None
                else {"kind": "none", "interrupts": dict(interrupts)}
            ),
            assets=tuple(Asset(name, len(data)) for name, data in assets.items()),
            images=tuple(Image(i.name, i.address) for i in inputs.images),
            quantum=quantum,
            translation_cache_size_bytes=(
                translation_cache_size_bytes
                if devices is not None or translation_cache_size_bytes is not None
                else self.DEFAULT_TRANSLATION_CACHE_SIZE_BYTES
            ),
        )
        self._execution = dict(definition.execution)
        self._devices = json.loads(json.dumps(dict(definition.devices)))
        # Each result carries its own copy of these declarations.
        self._execution_json = json.dumps(self._execution)
        self._devices_json = json.dumps(self._devices)
        self._device_assets = [
            {
                "name": asset.name,
                "size": len(asset.data),
                "sha256": hashlib.sha256(asset.data).hexdigest(),
            }
            for asset in device_assets
        ]
        self.board = make_board(definition, assets)
        try:
            for address, data in self._patches:
                self.board.write_memory(address, data)
            self._expected_images = [
                (i.address, self.read(i.address, len(i.data))) for i in inputs.images
            ]
            self._expected_by_address = dict(self._expected_images)
            # The state reset() returns to: images and patches, before the
            # fixture and any call.
            self._pristine: _native.Checkpoint | None = (
                self.board.checkpoint() if reusable else None
            )
            for address, data in self._fixture:
                self.board.write_memory(address, data)
        except BaseException:
            self.board.close()
            raise
        # Memory written since creation or the last reset, besides the
        # fixture and allocations: each call's stores and stub writes.
        self._written: list[Range] = []
        self._resettable = reusable

    def _fixture_ranges(self, fixture: list[Span]) -> _Spans:
        """Each fixture span, checked against the caller reservations and the
        other spans."""
        inputs = self.inputs
        ranges = _Spans()
        for address, data in fixture:
            span = _range(address, address + len(data))
            blocked = [
                inputs.scratch,
                (inputs.return_address, inputs.return_address + 4),
            ]
            if not _contains([inputs.stack], address, len(data)):
                blocked.append(inputs.stack)
            if any(span[0] < b and a < span[1] for a, b in blocked) or (
                ranges.overlaps(*span)
            ):
                raise ValueError("RAM fixture overlaps an image or caller reservation")
            ranges.insert(span)
        return ranges

    def pages_for(self, ram_fixture: Iterable[Span]) -> tuple[Range, ...]:
        """The 16 KiB RAM pages a caller with these inputs maps for this
        fixture: those of the images and reservations, and the fixture's."""
        return tuple(
            _merge(
                self._reserved_pages
                + [_page_span(a, a + len(data)) for a, data in ram_fixture]
            )
        )

    @property
    def ram_pages(self) -> tuple[Range, ...]:
        """The 16 KiB RAM pages this caller maps."""
        return self._ram_pages

    @property
    def resettable(self) -> bool:
        """Whether :meth:`reset` can start this caller again: it is open, it
        was created reusable, and its calls recorded every write."""
        return self._resettable and not self._closed

    def reset(self, *, ram_fixture: Iterable[Span]) -> None:
        """Start again as a fresh caller with the same inputs, patches,
        stubs, stops and observers and this RAM fixture would: the processor
        state and every written byte return to their state at creation,
        allocations are released, and the fixture is written. The fixture
        must need the same RAM pages (:meth:`pages_for`), so reads after a
        call reach exactly the memory a fresh caller's would."""
        pristine = self._pristine
        if not self._resettable or self._closed or pristine is None:
            raise RuntimeError("Reset requires an open caller created reusable")
        fixture = [(a, bytes(data)) for a, data in ram_fixture]
        ranges = self._fixture_ranges(fixture)
        if self.pages_for(fixture) != self._ram_pages:
            raise ValueError("RAM fixture needs other RAM pages than this caller")
        # Bytes the new fixture writes again need no return to creation.
        written = _difference(
            _merge(
                [(a, a + len(d)) for a, d in self._fixture + self._allocations]
                + self._written
            ),
            ranges,
        )
        # The checkpoint restores the processor and the pages the processor
        # wrote; host writes (fixture, stub writes, allocations) are returned
        # to their bytes at creation here, and restored pages that hold a
        # patch get it again.
        self.board.restore_checkpoint(pristine)
        for begin, end in written:
            self.board.write_memory(begin, self._initial_bytes(begin, end))
        for address, data in self._patches:
            self.board.write_memory(address, data)
        for address, data in fixture:
            self.board.write_memory(address, data)
        self._fixture, self._allocations = fixture, []
        self._alloc_next = self.inputs.scratch[0]
        self._written, self._failed = [], False

    def _initial_bytes(self, begin: int, end: int) -> bytes:
        """Memory at creation, before the fixture: image bytes with their
        patches, zero elsewhere."""
        data = bytearray(end - begin)
        spans = self._image_spans
        index = max(bisect.bisect_right(spans.starts, begin) - 1, 0)
        for low, high in spans.ranges[index:]:
            if low >= end:
                break
            if high > begin:
                image = self._expected_by_address[low]
                start, stop = max(low, begin), min(high, end)
                data[start - begin : stop - begin] = image[start - low : stop - low]
        return bytes(data)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *args: object) -> None:
        self.close()

    def close(self) -> None:
        if not self._closed:
            self.board.close()
            self._closed = True

    def read(self, address: int, size: int) -> bytes:
        return self.board.read_memory(address, size)

    def alloc(self, data: bytes | int, *, alignment: int = 16) -> int:
        if type(alignment) is not int or alignment < 1 or alignment & (alignment - 1):
            raise ValueError("Allocation alignment must be a positive power of two")
        if type(data) is int:
            if data < 1 or data > self.inputs.scratch[1] - self.inputs.scratch[0]:
                raise ValueError("Invalid allocation size")
            data = bytes(data)
        data = bytes(data)
        address = (self._alloc_next + alignment - 1) & -alignment
        if not data or address + len(data) > self.inputs.scratch[1]:
            raise ValueError("Allocation exceeds explicit scratch reservation")
        self.board.write_memory(address, data)
        self._allocations.append((address, data))
        self._alloc_next = address + len(data)
        return address

    def stub(
        self,
        target: int,
        *,
        returns: int | Callable[[StubContext], int] = 0,
        label: str = "",
        reads: Iterable[tuple[int, int | str | dict[str, int]]] = (),
        return_register: str = "x0",
    ) -> None:
        """Substitute a callee. ``return_register`` "d0" places the 64-bit return
        bits in D0 (the low half of V0) for a floating-point return; a float
        travels in the low 32 bits."""
        if return_register not in ("x0", "d0"):
            raise ValueError("Stub return register must be x0 or d0")
        if (
            type(target) is not int
            or target & 3
            or self._image_spans.holding(target, 4) is None
        ):
            raise ValueError("Stub requires an aligned address inside a declared image")
        if not isinstance(label, str) or target in self._stub_addresses:
            raise ValueError("Stub needs a unique address and text label")
        reads = tuple(reads)
        if any(
            type(i) is not int
            or not 0 <= i < 8
            or not (
                type(n) is int
                and 0 < n <= 1 << 20
                or isinstance(n, str)
                and n in {f"x{r}" for r in range(8)}
                or isinstance(n, dict)
                and set(n) == {"indirect", "size"}
                and type(n["indirect"]) is int
                and 0 <= n["indirect"] <= 1 << 20
                and type(n["size"]) is int
                and 0 < n["size"] <= 1 << 20
            )
            for i, n in reads
        ):
            raise ValueError(
                "Stub reads require argument 0..7 and a bounded size or x0..x7 size register"
            )
        reads = tuple(
            (i, {"argument": int(n[1:])} if isinstance(n, str) else n) for i, n in reads
        )
        dynamic = not isinstance(returns, int)
        if not isinstance(returns, int):
            self._handlers[target] = returns
        self._stub_addresses.add(target)
        self._stubs.append({
            "address": target,
            "returns": 0 if dynamic else _word(returns),
            "label": label,
            "reads": reads,
            "dynamic": dynamic,
            "return_register": return_register,
        })

    def stop_at(self, address: int, *, label: str = "") -> None:
        if type(address) is not int or address & 3 or not isinstance(label, str):
            raise ValueError("Stop requires an aligned address and text label")
        if address in self._stop_addresses:
            raise ValueError("Stop address already declared")
        self._stop_addresses.add(address)
        self._stops.append({"address": address, "label": label})

    def observe_at(self, address: int, *, label: str = "") -> None:
        """Record architectural registers before an admitted instruction, then continue."""
        if type(address) is not int or address & 3 or not isinstance(label, str):
            raise ValueError("Observer requires an aligned address and text label")
        if address in self._observer_addresses:
            raise ValueError("Observer address already declared")
        self._observer_addresses.add(address)
        self._observers.append({"address": address, "label": label})

    def _record_writes(self, result: dict[str, object]) -> None:
        """Remember what a call wrote, so reset() can return it. A caller
        whose calls wrote too many separate spans is no longer reset."""
        stores = cast(list[dict[str, int]], result["stores"])
        hits = cast(list[StubHit], result["stub_hits"])
        self._written += [(s["address"], s["address"] + s["size"]) for s in stores]
        self._written += [
            (w["address"], w["address"] + w["size"]) for h in hits for w in h["writes"]
        ]
        if len(self._written) > _RESET_WRITES:
            self._written = _merge(self._written)
        self._resettable = len(self._written) <= _RESET_WRITES

    def _callback(
        self, address: int, arguments: list[int], snapshots: list[Span]
    ) -> tuple[int, list[Span]]:
        context = StubContext(arguments, snapshots)
        value = _word(self._handlers[address](context))
        return value, context.writes

    def call(
        self,
        entry: int,
        *,
        args: Iterable[int] = (),
        max_instructions: int = 100000,
        allowed_code: Iterable[Range] | None = None,
        allowed_stores: Iterable[Range] | None = None,
        sp: int | None = None,
        registers: Mapping[str, int] | None = None,
        store_limit: int = 1 << 20,
        fragment_exit: Mapping[str, int] | None = None,
        observer_limit: int = 4096,
        system_reads: Iterable[tuple[str, int]] = (),
        system_values: Iterable[tuple[str, int]] = (),
        system_registers: Iterable[str] = (),
        entry_level: str = "el1",
        transaction_limit: int = 4096,
    ) -> HarnessResult:
        """Execute a routine with optional expected CPU-model system reads.

        Each ``system_reads`` pair names a read-only architectural register and
        its expected model value. Results include initial model values and MRS
        observations; for x31 the value is the model value because XZR discards
        the result. Values describe the execution model, not physical hardware.

        Each ``system_values`` pair declares the value the model returns for a
        register the CPU core does not implement, named either architecturally
        or systematically such as ``S3_1_C15_C2_1``. The declaration is that
        register's state for the call: the guard writes the declared value and
        retires each read, updates it on each write, and records the value in
        every observation as ``declared``.
        """
        if self._closed or self._failed:
            raise RuntimeError("Create a fresh caller after closing or a failed call")
        args = tuple(_word(value) for value in args)
        if len(args) > 8 or type(max_instructions) is not int or max_instructions < 1:
            raise ValueError(
                "AArch64 accepts x0-x7 arguments and a positive instruction limit"
            )
        if type(entry) is not int or entry & 3:
            raise ValueError("Entry requires an aligned AArch64 address")
        sp = self.inputs.stack_pointer if sp is None else _word(sp)
        if sp & 15 or not self.inputs.stack[0] < sp < self.inputs.stack[1]:
            raise ValueError("Stack requires 16-byte alignment inside its reservation")
        default_code = [
            (i.address, i.address + len(i.data))
            for i in self.inputs.images
            if i.executable
        ]
        executable = _merge(
            default_code if allowed_code is None else [_range(*r) for r in allowed_code]
        )
        if not executable or any(
            a & 3 or b & 3 or self._image_spans.holding(a, b - a) is None
            for a, b in executable
        ):
            raise ValueError("Allowed code must be aligned spans of declared images")
        if not _contains(executable, entry, 4):
            raise ValueError("Initial entry must lie within declared executable code")
        code = _Spans(executable)
        if any(
            code.overlaps(address, address + len(data))
            for address, data in self._fixture
        ):
            raise ValueError("RAM fixture overlaps executable bytes")
        for a, b in executable:
            # Each span lies inside one image (checked above).
            base = cast(Range, self._image_spans.holding(a, b - a))[0]
            expected = self._expected_by_address[base]
            if self.read(a, b - a) != expected[a - base : b - base]:
                raise ValueError("Code image differs from declared bytes and patches")
        reg_values, vector_values = [], []
        for name, value in (registers or {}).items():
            if name in {f"x{n}" for n in range(31)}:
                reg_values.append((int(name[1:]), _word(value)))
            elif name in {f"d{n}" for n in range(32)}:
                vector_values.append((int(name[1:]), _word(value)))
            else:
                raise ValueError("Initial registers must name x0..x30 or d0..d31")
        readable = _merge(
            self._image_ranges
            + [(a, a + len(d)) for a, d in self._fixture + self._allocations]
            + [self.inputs.stack]
        )
        writable = _difference(
            _merge(
                [(a, a + len(d)) for a, d in self._fixture + self._allocations]
                + [self.inputs.stack]
            ),
            code,
        )
        if allowed_stores is not None:
            writable = _merge(
                _intersect(writable, [_range(*r) for r in allowed_stores])
                + [self.inputs.stack]
            )
        options = {
            "stop_addresses": [s["address"] for s in self._stops],
            "observe_addresses": [o["address"] for o in self._observers],
            "observer_limit": observer_limit,
            "system_reads": [(name, _word(value)) for name, value in system_reads],
            "system_values": [(name, _word(value)) for name, value in system_values],
            "system_registers": list(system_registers),
            "entry": entry,
            "entry_level": entry_level,
            "arguments": args,
            "return_address": self.inputs.return_address,
            "stack_pointer": sp,
            "stack": self.inputs.stack,
            "max_instructions": max_instructions,
            "quantum": self.quantum,
            "executable": executable,
            "readable": readable,
            "writable": writable,
            "devices": [
                list(w)
                for w in (self.inputs.devices.windows if self.inputs.devices else ())
            ],
            "transaction_limit": transaction_limit,
            "store_limit": store_limit,
            "stubs": self._stubs,
            "registers": reg_values,
            "vector_registers": vector_values,
            "fragment_exit": dict(fragment_exit or {}),
        }
        # A call that ends without a result may have written anywhere.
        resettable, self._resettable = self._resettable, False
        result = _json_object(
            json.loads(
                self.board.native.call_aarch64(json.dumps(options), self._callback)
            )
        )
        self._failed = result["failure"] is not None
        if resettable:
            self._record_writes(result)
        result.update(
            images=[
                dict(name=i.name, **_receipt(i.address, len(i.data)))
                for i in self.inputs.images
            ],
            code=[_receipt(a, b - a) for a, b in executable],
            patches=[_receipt(a, len(d)) for a, d in self._patches],
            ram_fixture=[_receipt(a, len(d)) for a, d in self._fixture],
            allocations=[_receipt(a, len(d)) for a, d in self._allocations],
            stubs=list(self._stubs),
            stops=list(self._stops),
            observers=list(self._observers),
            allowed_code=[list(r) for r in executable],
            allowed_stores=[list(r) for r in writable],
            readable=[list(r) for r in readable],
            caller=options,
            profile=dict(self.inputs.identity or {}),
            execution=json.loads(self._execution_json),
            devices=json.loads(self._devices_json),
            device_assets=[dict(asset) for asset in self._device_assets],
            native_identity={
                "version": _native.VERSION,
                "unicorn_abi": _native.UNICORN_ABI,
                "target": _native.TARGET,
                "rustc": _native.RUSTC_VERSION,
            },
            runtime="shared",
            architecture="aarch64",
            vector_initial_state=(
                "v0-v31, FPCR and FPSR initialized to zero for each call; "
                "declared d registers set the low 64 bits of their V register"
            ),
            limits=(
                "Isolated synthetic caller state; device behavior is only the declared native models; "
                "no MMU, cache, reset, boot, timing or hardware success established"
                if self.inputs.devices
                else "Isolated synthetic caller state; no MMU, cache, device, reset, boot, timing or hardware success established"
            ),
        )
        return cast(HarnessResult, result)
