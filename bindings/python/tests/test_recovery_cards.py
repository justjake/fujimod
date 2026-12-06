"""The SD card builders the Python package offers beside `recovery.build`."""

import pytest

from fujimod import recovery


@pytest.mark.parametrize("build", [recovery.green_led, recovery.rescue_baseline])
def test_a_card_builder_refuses_a_firmware_without_a_recipe(build):
    with pytest.raises(ValueError):
        build("no-such-firmware-000", b"")


@pytest.mark.parametrize("build", [recovery.green_led, recovery.rescue_baseline])
def test_a_card_builder_refuses_bytes_that_are_not_the_firmware(build):
    # A bundled recipe names its update's size and hash, so other bytes never build a card.
    assert recovery.recipe("x70-110")
    with pytest.raises(ValueError):
        build("x70-110", b"not a firmware update")
