from helpers import analyze, percentile

logs = """
12:00 /login 200 44ms
12:00 /map 200 89ms
12:01 /login 200 52ms
12:02 /chat 200 18ms
12:03 /map 503 430ms
12:04 /login 200 49ms
12:04 /chat 200 21ms
incomplete record
12:05 /map 200 121ms
12:05 /login 500 190ms
12:06 /chat 200 12ms
""".strip().splitlines()

routes, failures, skipped = analyze(logs)
count = sum(map(len, routes.values()))
print(f"HTTP | {count} requests | {len(failures)} errors | {skipped} invalid")
print("route     n   p50   p95   latency (ms)")
for route, times in sorted(routes.items(), key=lambda row: -row[1][-1]):
    p50, p95 = (percentile(times, p) for p in (0.50, 0.95))
    bar = "#" * ((p95 + 24) // 25)
    print(f"{route:8} {len(times):2} {p50:5} {p95:5}   {bar}")
for clock, route, status in failures:
    print(f"  {clock}  {route} -> HTTP {status}")
