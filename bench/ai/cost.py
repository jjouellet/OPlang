"""What it cost an AI to write a program, and what it looked at outside of its own folder, out of a transcript of Claude Code.
python3 -I cost.py FOLDER/NAME=TRANSCRIPT ..."""
import datetime, json, os, re, sys
print(f"{'':8}{'minutes':>8}{'answers':>9}{'calls':>7}{'written':>9}{'new read':>10}{'read again':>12}   model")
for a in sys.argv[1:]:
    folder, path = a.split("=", 1)
    folder = os.path.abspath(folder)
    seen, times, calls, models, outside = {}, [], set(), set(), set()
    for line in open(path, encoding="utf-8"):
        try:
            l = json.loads(line)
        except ValueError:
            continue
        if l.get("timestamp"):
            times.append(datetime.datetime.fromisoformat(l["timestamp"].replace("Z", "+00:00")))
        m = l.get("message") or {}
        if m.get("role") == "assistant" and m.get("usage"):
            seen[m.get("id")] = m["usage"]; models.add(m.get("model"))   # One answer can be on several lines.
            for c in m["content"]:
                if isinstance(c, dict) and c.get("type") == "tool_use":
                    calls.add(c.get("id") or len(calls))   # The same line can be there twice.
                    for p in re.findall(r"/(?:home|root|tmp|etc|Users)/[^\s\"'`;|)&<>\\]*", json.dumps(c.get("input"), ensure_ascii=False)):
                        if p != folder and not p.startswith(folder + "/"):   # op10 is not in op1.
                            outside.add(p[:150])
    total = lambda k: sum(x.get(k) or 0 for x in seen.values())
    print(f"{os.path.basename(folder):8}{(max(times) - min(times)).total_seconds() / 60:8.1f}{len(seen):9}{len(calls):7}{total('output_tokens'):9,}"
          f"{total('input_tokens') + total('cache_creation_input_tokens'):10,}{total('cache_read_input_tokens'):12,}   {', '.join(sorted(map(str, models)))}")
    if outside:
        print(f"        looked at: {sorted(outside)}")
