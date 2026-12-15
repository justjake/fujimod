# Additional conversion profile controls

`profile::Settings` supports an optional `shooting_condition: "ON" | "OFF"`
and the white balance modes `CUSTOM_1`, `CUSTOM_2`, `CUSTOM_3`,
`AUTO_WHITE_PRIORITY`, and `AUTO_AMBIENCE_PRIORITY` in job JSON.

```json
{
  "shooting_condition": "OFF",
  "white_balance": "AUTO_WHITE_PRIORITY",
  "white_balance_shift_red": -2
}
```

X RAW Studio XML import also accepts `ShootingCondition` set to `ON` or `OFF`.
Shooting Condition patches the word at `0x201` to 1 or 2. Omission preserves
the camera's uploaded-RAF profile value. This is separate from the WB source
word. `AS_SHOT` writes WB source 1. An explicit mode writes WB source 2 and
the mode code. Custom WB selects a measurement already stored on the camera.
The calibration remains on that camera. Portable recipe conversion
reports custom WB and Shooting Condition as RAW-only instead of losing them.
Kelvin remains valid only with `KELVIN` white balance.

## Encoding references

- [libfuji's D185 field map and parser](https://github.com/petabyt/libfuji/blob/a3bd237/fp/src/d185.c): Shooting Condition at index 0 relative to `0x201`, with separate WB source and mode words.
- [libfuji's enums](https://github.com/petabyt/libfuji/blob/a3bd237/fp/src/fp.h): Shooting Condition 1/2 and custom WB `0x8008`/`0x8009`/`0x800A`.
- [Pinned conversion profile reference](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/06-conversion-profile.md#parameter-table): D185 WB modes follow the nonzero D199 values; custom WB is present in captured profiles.
- [Pinned WB encoding evidence](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/03-encodings.md#0xd199-white-balance-mode): Auto White Priority `0x8020`, Auto Ambience Priority `0x8021`, and custom measurement slots.

The camera may refuse a setting or ignore a combination of overrides. Existing
profile readback checks still apply. The SDK leaves unrequested words intact.
