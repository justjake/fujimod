# Live view cost

Target: REC live view at three times camera speed, 0.33 CPU seconds per
emulated second, with bit-identical output. Measured 2026-10-23 on the X70
with the default RAF scene (release extension, `rec_profile.py`, 2 emulated
seconds, 10 frames): 0.93 CPU s per emulated second, of which the statistics
producer (`isp-block18000`) takes 90 ms per frame and each of the two image
output channels about 30 ms.

The scene is static, yet every frame repeats the full image path. The hot
frames are `ExposedFrame::sample`, `Scene::linear`, `Scene::row`,
`Scene::binned`, `readout::horizontal_row`, `encode_response_coordinates` and
`radiometric::Image::color`.

## Image caches

- `radiometric::Renderer::capture` reuses a matching image and its cached
  renders and measurements.
- `Projection` caches scene pixels, binned scenes and linear projections
  separately from exposure response encoding. The projection cache keys
  include the scene, focus and geometry used to produce the linear values.
- `bin_exposure` and `prepare_binned_windows` read cached binned scenes.
- Consumers of the same captured image can reuse a projection or render
  when their inputs match. Regression tests compare cached and uncached
  pixels and check reuse across exposure changes.
