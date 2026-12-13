"""Write watches take their address maps from the built board."""

from fujimod.emulator import Xp4Definition, make_board


def test_write_watch_needs_no_mappings_in_the_session_definition() -> None:
    # An XP4 session definition declares no execution mappings.
    board = make_board(
        Xp4Definition(
            options={
                "ram_size": 65536,
                "cores": 1,
                "discovery": False,
                "cbar": 0xFFFF0000,
            }
        ),
        {},
    )
    try:
        board.native.memory_write_watch_begin([(0x1000, 0x1010)])
        assert board.native.memory_watch_enabled()
        board.native.memory_watch_end()
    finally:
        board.close()
