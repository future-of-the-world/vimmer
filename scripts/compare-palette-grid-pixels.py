#!/usr/bin/env python3
"""Compare decoded RGBA exactly (PNG encoding/metadata need not match)."""
import argparse
import json
import pathlib
import struct
import subprocess
import sys


def decode(path):
    with path.open('rb') as file:
        header = file.read(24)
    assert header[:8] == b'\x89PNG\r\n\x1a\n' and header[12:16] == b'IHDR', path
    width, height = struct.unpack('>II', header[16:24])
    assert 0 < width <= 4096 and 0 < height <= 4096, path
    pixels = subprocess.run(
        ['ffmpeg', '-v', 'error', '-i', str(path), '-map', '0:v:0', '-frames:v', '1',
         '-f', 'rawvideo', '-pix_fmt', 'rgba', '-'],
        check=True, capture_output=True,
    ).stdout
    assert len(pixels) == 4 * width * height, path
    assert len(set(pixels[::4])) > 1, f'blank/uniform readback: {path}'
    return width, height, pixels


def compare(a, b):
    width, height, reference = decode(a)
    new_width, new_height, candidate = decode(b)
    assert (width, height) == (new_width, new_height), (a, b)
    out = {'reference': str(a), 'candidate': str(b), 'size': [width, height],
           'differentPixels': 0, 'maxChannelDelta': 0}
    if reference != candidate:
        first = None
        for i in range(0, len(reference), 4):
            before, after = reference[i:i+4], candidate[i:i+4]
            if before != after:
                out['differentPixels'] += 1
                out['maxChannelDelta'] = max(out['maxChannelDelta'], *(abs(x-y) for x, y in zip(before, after)))
                if first is None:
                    first = {'xy': [(i // 4) % width, i // 4 // width],
                             'reference': list(before), 'candidate': list(after)}
        out['firstDifference'] = first
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference', type=pathlib.Path)
    parser.add_argument('candidate', type=pathlib.Path, nargs='?',
                        help='omit to compare a browser pixels run from its results.json')
    args = parser.parse_args()
    pairs = []
    if args.candidate is None:
        report = json.loads((args.reference / 'results.json').read_text())
        assert report['passed'] and report['gridTrial'] == 'pixels'
        fixtures = report['pixelPairs']
        assert [x['label'] for x in fixtures] == ['detail', 'wide', 'wide-half', 'narrow-no-grid']
        for fixture in fixtures:
            a, b, a2 = (args.reference / x['file'] for x in fixture['images'])
            pairs.extend([(a, a2), (a, b)])
    else:
        for name in ['fullmap-live-crossing', 'fullmap-interrupted-crossing',
                     'fullmap-half-retrace', 'fullmap-clear-layers', 'fullmap-none-publication']:
            pairs.append((args.reference / f'{name}.png', args.candidate / f'{name}.png'))
    result = [compare(*pair) for pair in pairs]
    print(json.dumps(result, indent=2))
    return int(any(pair['differentPixels'] for pair in result))


if __name__ == '__main__':
    sys.exit(main())
