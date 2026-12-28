"""The middle of several rounds of bench/run.sh, which gives a line for each: server, page, requests per second, p99, and ERRORS if there were some."""
import re, statistics, sys
def ms(t):  # wrk writes 850.00us, 1.20ms, 2.00s or 1.00m.
    n, unit = re.fullmatch(r"([\d.]+)(us|ms|s|m)", t).groups()
    return float(n) * {"us": 0.001, "ms": 1, "s": 1000, "m": 60000}[unit]
rounds = {}
for line in sys.stdin:
    server, page, speed, p99, *errors = line.split()
    rounds.setdefault((page, server), []).append((float(speed), ms(p99), errors))
print(f"{'page':14}{'server':12}{'req/s (median)':>15}{'range':>18}{'p99 (median)':>14}")
for (page, server), all in rounds.items():
    speeds, p99s, errors = zip(*all)
    failed = sum(map(bool, errors))
    print(f"{page:14}{server:12}{statistics.median(speeds):15,.0f}{min(speeds):9,.0f}-{max(speeds):,.0f}{statistics.median(p99s):12.2f}ms" + (f"  ERRORS in {failed} of {len(all)}" if failed else ""))
