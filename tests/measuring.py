"""Whether the scripts that sum up measurements do that right, with invented ones."""
import json, os, subprocess, sys, tempfile
here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
def said(script, *args, given=""):
    return subprocess.run([sys.executable, "-I", f"{here}/bench/{script}", *args], input=given, capture_output=True, text=True, check=True).stdout.splitlines()
failed = []
def check(name, ok, *seen):
    if not ok: failed.append(name); print("FAIL ", name, *seen)

# The round with the middle speed is not the one with the middle p99.
rows = said("middle.py", given="a /x 100 1.00ms\na /x 200 9.00ms\na /x 300 2.00ms\n")
check("the middle of each", rows[1].split() == ["/x", "a", "200", "100-300", "2.00ms"], rows)
rows = said("middle.py", given="a /x 100 500.00us\na /x 300 1.50s\nb /x 5 1.00m ERRORS\nb /x 5 1.00m\n")
check("an even number, and other units", rows[1].split() == ["/x", "a", "200", "100-300", "750.25ms"], rows)
check("rounds with errors", rows[2].endswith("60000.00ms  ERRORS in 1 of 2"), rows)

def line(id, *calls, input={}):
    return json.dumps({"timestamp": "2026-01-01T00:00:00Z", "message": {"id": id, "role": "assistant", "model": "m", "usage": {"output_tokens": 25},
        "content": [{"type": "tool_use", "input": input, **({"id": c} if c else {})} for c in calls]}}) + "\n"
with tempfile.TemporaryDirectory() as dir:
    def cost(*lines):
        with open(f"{dir}/t", "w") as f: f.writelines(lines)
        return said("ai/cost.py", f"{dir}/op1={dir}/t")[1].split()[2:5]
    def looked(at): cost(line("a", "1", input={"command": f"cat {at}"})); return said("ai/cost.py", f"{dir}/op1={dir}/t")[2:]
    check("a line that is there twice", cost(line("a", "1"), line("a", "1")) == ["1", "1", "25"])
    check("two calls in one answer", cost(line("a", "1"), line("a", "2"), line("b", "3")) == ["2", "3", "50"])
    check("calls without an id", cost(line("a", None, None, "1")) == ["1", "3", "25"])
    check("its own folder is no other one", [looked(f"{dir}/op1"), looked(f"{dir}/op1/a")] == [[], []], looked(f"{dir}/op1"))
    check("but one with a longer name is", f"{dir}/op10/a" in "".join(looked(f"{dir}/op10/a")), looked(f"{dir}/op10/a"))
print(f"{8 - len(failed)} of 8 checks of the measuring scripts passed")
sys.exit(bool(failed))
