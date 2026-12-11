from collections.abc import Callable
from typing import overload

UC_ARCH_ARM: int
UC_HOOK_CODE: int
UC_MODE_ARM: int

class Uc:
    def __init__(self, arch: int, mode: int, cpu: int | None = None) -> None: ...
    def mem_map(self, address: int, size: int, perms: int = ...) -> None: ...
    def mem_read(self, address: int, size: int) -> bytearray: ...
    def mem_write(self, address: int, data: bytes) -> None: ...
    def reg_read(self, reg_id: int) -> int: ...
    def reg_write(self, reg_id: int, value: int) -> None: ...
    def emu_start(
        self, begin: int, until: int, timeout: int = 0, count: int = 0
    ) -> None: ...
    # Code-hook callbacks receive (engine, address, size, user_data).
    @overload
    def hook_add(
        self,
        htype: int,
        callback: Callable[[Uc, int, int, None], object],
        user_data: None = None,
        begin: int = 1,
        end: int = 0,
    ) -> int: ...
    @overload
    def hook_add[T](
        self,
        htype: int,
        callback: Callable[[Uc, int, int, T], object],
        user_data: T,
        begin: int = 1,
        end: int = 0,
    ) -> int: ...
