# FujiMod QR sharing

[FujiMod QR sharing](https://fujimod.com/qr) works through the camera display
and lens. The Rust library handles the two FujiMod v1 links without USB, Wi-Fi
or Bluetooth. A camera needs the FujiMod scanner to read a phone display.
Stock camera recipe writes use a separate [USB workflow](../fuji-ptp/SETTINGS.md).

The scanner accepts only FujiMod v1 links. Reject bare encoded data, plain
JSON and unrelated links without opening a browser or sending a camera command.

- To share from the app, construct a `Document` from a FujiMod recipe or
  settings file. Draw `symbol()` with square, unscaled modules at an integer
  pixel size and a white margin of at least four modules. On the camera,
  choose DRIVE → QR CODE SCANNER, review the result and select ADD TO LIBRARY
  for a recipe or APPLY ONCE for settings.
- To share from the camera, select SHOW QR CODE on a saved recipe. Scan with
  the platform barcode reader and pass its text to `Document::parse`. Use
  `kind()` and `json()` to review the document without opening a browser.

```rust
use fujimod_qr::{Document, Kind};

let recipe = Document::new(Kind::Recipe, r#"{"name":"Street","film_simulation":"Classic Chrome"}"#)?;
let link = recipe.link()?;
let received = Document::parse(&link)?;
assert_eq!(received.json(), recipe.json());
# Ok::<(), fujimod_qr::Error>(())
```

Recipe links use `https://fujimod.com/recipe#?v1=<payload>`. Settings links
use `https://fujimod.com/settings#?v1=<payload>&id=<id>`. IDs contain 1–64
ASCII letters, digits, hyphens or underscores. The payload is minified UTF-8
JSON compressed with heatshrink (window 9, lookahead 4) and encoded as
unpadded base64url. The document limit is 2,048 bytes. A link can exceed
the capacity of a medium-error-correction QR symbol. Handle `Error::Symbol`
by reducing the document size.

The codec preserves document fields such as author attribution and processor
overrides. It checks the envelope and JSON object syntax. The receiving
camera validates individual settings. Settings approvals depend on the ID
and exact decoded bytes, so an edit can require a new review. Scanning a
link never issues a camera command. Keep the full document when sharing.
A partial PTP property patch has different defaults and field names.
