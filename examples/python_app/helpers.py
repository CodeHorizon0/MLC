import math
import re
from collections import defaultdict

LINE = re.compile(r"(\d\d:\d\d) ([a-z/]+) (\d{3}) (\d+)ms")


def analyze(lines):
    by_route = defaultdict(list)
    failures = []
    skipped = 0
    for line in lines:
        match = LINE.fullmatch(line)
        if not match:
            skipped += 1
            continue
        clock, route, status, delay = match.groups()
        by_route[route].append(int(delay))
        if int(status) >= 500:
            failures.append((clock, route, status))

    for delays in by_route.values():
        delays.sort()
    return by_route, failures, skipped


def percentile(sorted_samples, fraction):
    if not sorted_samples or not 0 < fraction <= 1:
        raise ValueError("invalid percentile")
    return sorted_samples[math.ceil(len(sorted_samples) * fraction) - 1]
