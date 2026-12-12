# Star focus measurements

`star_focus::measure(Plane, Roi, Options)` accepts caller-decoded **linear**
nonnegative f32 luminance with explicit row stride and ROI. No JPEG decoding,
gamma conversion, lens movement or camera access occurs. Pixel padding is not
read. A maximum of 262,144 ROI pixels bounds temporary allocations and sorting.
Use a small ROI containing one isolated, adequately sampled star, with blank
background on all four edges. Default saturation is 1.0; set it to the actual
clipping value in the input's units (including when samples are unnormalized).

The ROI border median estimates background; scaled median absolute deviation
estimates noise. An eight-connected source is grown from the brightest pixel,
using the larger of the noise threshold, explicit minimum contrast and 1% of
peak contrast. Background-subtracted source flux defines a centroid and the
radius enclosing half that flux. Twice that radius is the HFD in pixels. The
radius uses a finite-pixel second-moment correction (1/6 pixel²) and linear
interpolation across cumulative flux samples. This is a sampled approximation,
not a subpixel PSF fit. Excluding faint wings makes comparisons most useful at
fixed exposure, ROI, processing and detection thresholds.

Diagnostics distinguish malformed data, no source, too few pixels (such as a
hot pixel), source touching the ROI, saturation, and a separate competing bright
source. Blended sources, background gradients, diffraction artifacts and stars
smaller than a few pixels can bias the metric. Confidence is the heuristic
`peak / (peak + detection_floor)`, not a probability, calibrated uncertainty or
proof that the detected source is a star. Saturated/clipped measurements are
rejected rather than reported as good focus.

`Sweep<P>::observe(position, measurement_result)` keeps the valid measurement
with the lowest observed HFD above a caller-selected confidence threshold.
Positions are opaque caller values; there are no lens units, extrapolation,
quadratic fits or assumed monotonic focus commands. Invalid samples increment
`rejected` and preserve the best observation. With no valid samples `best` is
`None`; `last_diagnostic` explains the most recent rejection. Equal HFD retains
the earlier sample. The caller must keep frames, focus position and settled lens
state associated and enforce consistent acquisition across the sweep.

The public [pinned tether notes](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#6-exposure-focus-and-the-af-grid)
mention HFD focus sweeps as weak evidence, measured indoors only. They motivate
this independent numerical utility, not a hardware/sky qualification. Synthetic
Gaussian, noisy-background, stride, malformed-input and diagnostic tests cover
the implementation without camera data.
