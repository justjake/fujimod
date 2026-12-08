"""Convert the observed X-A3 OpenVG-style path subset to an SVG preview."""

from math import isfinite
from struct import unpack


def render_svg(segments, coordinates):
    commands = {0: ('Z', 0), 2: ('M', 2), 4: ('L', 2), 10: ('Q', 4)}
    if len(coordinates) % 4:
        raise ValueError('Coordinate data is not complete 32-bit words')
    values = unpack(f'<{len(coordinates) // 4}f', coordinates)
    if not values or len(values) % 2 or not all(isfinite(v) for v in values):
        raise ValueError('Coordinates are empty, unpaired, or contain invalid floats')
    out = []
    cursor = 0
    active = False
    for segment in segments:
        if segment not in commands:
            raise ValueError(f'Unsupported contour segment 0x{segment:02X}')
        command, length = commands[segment]
        if cursor + length > len(values):
            raise ValueError('Contour segment requires coordinates beyond data length')
        if command == 'M':
            if active:
                raise ValueError('Missing close segment before a new contour')
            active = True
        elif not active:
            raise ValueError('Contour has no starting point')
        if command == 'Z':
            active = False
        out.append(command + (' ' + ' '.join(f'{x:.7g}' for x in values[cursor:cursor + length]) if length else ''))
        cursor += length
    if active or cursor != len(values):
        raise ValueError('Contour is not closed or coordinate count mismatch')
    xmin, xmax = min(values[::2]), max(values[::2])
    ymin, ymax = min(values[1::2]), max(values[1::2])
    margin = 3
    x, y = xmin - margin, -ymax - margin
    width, height = xmax - xmin + 2 * margin, ymax - ymin + 2 * margin
    path = ' '.join(out)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x:.7g} {y:.7g} {width:.7g} {height:.7g}">\n'
            f'<path d="{path}" transform="scale(1,-1)" fill="#111" fill-rule="nonzero"/>\n'
            '</svg>\n')
