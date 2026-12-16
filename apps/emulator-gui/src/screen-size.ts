/** The camera screen's diagonal. The X-T20's is 3.0 inches, as are most X bodies'. */
export const SCREEN_DIAGONAL_INCHES = 3.0;

/** The display's size in points when it is as big as a screen with this diagonal. */
export function actualScreenSize(pointsPerInch: number, aspect: number, diagonal: number) {
  const height = (diagonal / Math.hypot(aspect, 1)) * pointsPerInch;
  return { width: height * aspect, height };
}
