"""Recovery binding checks that need no update file."""

import unittest

from fujimod import recovery


class Build(unittest.TestCase):
    def test_the_internal_flash_build_is_a_startup(self) -> None:
        with self.assertRaisesRegex(ValueError, "internal-flash build is a startup"):
            recovery.build("x100vi-131", b"", internal_flash=True)

    def test_the_internal_flash_startup_checks_the_update(self) -> None:
        with self.assertRaisesRegex(ValueError, "Update size differs from recipe"):
            recovery.build("x100vi-131", b"", startup=True, internal_flash=True)

    def test_the_fast_sd_card_read_stays_with_the_recovery_card(self) -> None:
        with self.assertRaisesRegex(ValueError, "fast SD card read"):
            recovery.build(
                "x100vi-131",
                b"",
                startup=True,
                sd_card_read="fast",
                internal_flash=True,
            )

    def test_the_load_failure_fallback_needs_the_internal_flash_startup(self) -> None:
        with self.assertRaisesRegex(ValueError, "fallback requires an internal-flash"):
            recovery.build("x100vi-131", b"", startup=True, fallback_wait_seconds=5)


if __name__ == "__main__":
    unittest.main()
