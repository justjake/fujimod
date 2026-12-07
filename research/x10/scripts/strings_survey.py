#!/usr/bin/env python3
"""Extract printable ASCII strings (>= N chars) from the RAM image with addresses."""
import re, sys, json
img = open(sys.argv[1], 'rb').read()
n = int(sys.argv[2]) if len(sys.argv) > 2 else 5
out = []
for m in re.finditer(rb'[\x20-\x7e\t]{%d,}' % n, img):
    out.append((m.start(), m.group().decode('ascii')))
json.dump(out, open(sys.argv[3], 'w'))
print(len(out), "strings")
