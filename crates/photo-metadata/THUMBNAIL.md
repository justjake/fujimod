# Embedded EXIF thumbnails

`embedded_thumbnail(prefix, file_size)` returns a borrowed JPEG slice from
EXIF IFD1 in a JPEG or RAF preview prefix. It does not copy or decode image
pixels, fetch bytes, or fall back to the full-resolution image. RAF uses the
existing validated preview range. JPEG uses the existing first-APP1 scanner
and TIFF endian readers. The scan is limited to 1 MiB of JPEG prefix. An APP1
segment itself is bounded by its 16-bit JPEG length.

The parser follows IFD0's next-directory pointer to IFD1 and reads LONG/count-1
JPEGInterchangeFormat (0x0201) and JPEGInterchangeFormatLength (0x0202). If
Compression (0x0103) is present, it must be SHORT/count-1 and 6 for JPEG.
Both TIFF byte orders are supported. It checks file size, RAF preview range,
APP1 containment, complete directory tables, duplicate relevant tags, offsets,
structure overlap, and thumbnail SOI/EOI markers. These markers do not establish
that an image decoder will accept the JPEG.

Unsupported containers, no IFD1, no thumbnail tags, and non-JPEG compression
return `None`. A RAF prefix not yet reaching its preview also returns `None`.
Incomplete JPEG segments or TIFF structures return errors, as do contradictory
or out-of-bounds pointers. The caller can fetch a larger bounded prefix if
appropriate. The first complete EXIF APP1 and its thumbnail are sufficient. Later duplicate
APP1 segments, unrelated metadata fields, additional IFD chains and thumbnail
orientation are not interpreted. TIFF-strip and HEIF thumbnails are unsupported.

Field semantics follow the public [Exiv2 EXIF tag reference](https://exiv2.org/tags.html)
(IFD1, Compression, JPEGInterchangeFormat and JPEGInterchangeFormatLength).
This implementation reuses this crate's container and TIFF parsing primitives. Synthetic tests cover endian
handling, borrowed output, prefix/RAF bounds, malformed entries and absence.
