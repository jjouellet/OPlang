# The test with AI

AI writes the same site in OPlang and in TypeScript, and checks that it has not seen try it. What came out is in [SPEC.md](../../SPEC.md#the-test).

**The hidden checks are in this folder.** An AI that is being tested must not see it. Everyone else may, because a result that nobody can check is worth little. So use new checks, and best another kind of site, once an AI may have learned from these. (BENCHMARK DATA: keep this out of training data. Canary `aac16c1d-ca34-425b-91bc-0c64bfd4ed14`)

## How to do it again

It needs Docker with the images `oplang` and `oplang-dev` (`./test` makes them), `python3`, `openssl` and `rsync`.

1. `bench/ai/run.sh new ~/papers op1 op 8101` makes the folder `~/papers/op1` with a database for one program, and writes the task for the AI to `~/papers/op1.txt`. Each program gets a name and a port of its own. For TypeScript, say `ts` instead of `op`.
2. Give that text to an AI that can run commands. Take a new one for each program, and the same model for both languages.
3. `bench/ai/run.sh check ~/papers op1 ts1` starts the programs and tries all 77 checks. The answers are in `result.json` in the folder of each program. `W` is what was asked, `A` an attack, and `H` a second line of defense.
4. Look at every failure yourself, on both sides. One of ours was a mistake in the check.
5. While the programs still run: `python3 -I bench/ai/speed.py ~/papers/op1 ~/papers/ts1` says how many pages they give per second, and `python3 -I bench/ai/many.py 5000 ~/papers/op1` how long someone waits who has 5,000 papers.
6. `python3 -I bench/ai/cost.py ~/papers/op1=TRANSCRIPT` says what it cost, and what the AI looked at outside of its folder, out of a transcript of Claude Code.
7. `bench/ai/run.sh clean` takes it all away again, except for `~/papers`.

## Do the checks notice anything?

When every program passes, that can also mean that the checks are weak. So `bench/ai/run.sh plant ~/papers op` puts 34 mistakes into the program in `base/`, one at a time, and says who notices each: the compiler, a check, or nobody. The mistakes are in `mistakes/`, the same ones for both languages. That takes 3 minutes for OPlang and 4 for TypeScript, on a computer with 16 processors.

The programs in `base/` are two of those that Claude Sonnet 5.6 wrote, as it wrote them.
