"""The SD card builders the Python package offers beside `recovery.build`."""

from collections.abc import Callable

import pytest
from fujimod import recovery

CardBuilder = Callable[[str, bytes], dict[str, bytes]]
BUILDERS: list[CardBuilder] = [recovery.green_led, recovery.rescue_baseline]


@pytest.mark.parametrize("build", BUILDERS)
def test_a_card_builder_refuses_a_firmware_without_a_recipe(build: CardBuilder) -> None:
    with pytest.raises(ValueError):
        build("no-such-firmware-000", b"")


@pytest.mark.parametrize("build", BUILDERS)
def test_a_card_builder_refuses_bytes_that_are_not_the_firmware(
    build: CardBuilder,
) -> None:
    # A bundled recipe names its update's size and hash, so other bytes never build a card.
    assert recovery.recipe("x70-110")
    with pytest.raises(ValueError):
        build("x70-110", b"not a firmware update")
