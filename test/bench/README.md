# bench - how fast are the shells, blood included

Plan step 1 of bleed: before building anything, measure where a shell's time goes. All shells run inside the pinned
VM (`../shells vm`), so the kernel and the shell versions are the same on every host. Not a claim about bleed: bleed
does not exist yet. This is the yardstick it will be held against.

## Files

| File | What |
|---|---|
| `w/NAME.sh` | the workload for dash, bash, ksh, mksh, zsh and busybox ash (one POSIX file) |
| `w/NAME.fish`, `w/NAME.bx` | the same workload written the usual way in fish and in blood |
| `run` | runs in the VM/box: checks each script's output against dash, then times it with hyperfine; prints ENV/CHECK/RESULT lines |
| `report` | turns those lines into a table and a ratio to dash |
| `go` | stages the files, runs `run` in the VM, prints the report and saves it as `results-DATE.txt` |
| `blood-build` | builds blood at a pinned commit with the box's gcc and blood's own flags (blood is GPL-3.0: only run as a program, nothing copied) |

Use: `../shells build && ../shells vm-build && ./blood-build && ./go -r 15 -w 3` (`-S dash,blood` and `-W arith,glob` narrow it).

## Workloads

| Name | What it does | Why |
|---|---|---|
| empty | print one line | startup cost |
| arith | 50000 rounds of a linear congruential generator | pure interpreter loop and integer arithmetic |
| strings | 20000 appends and length checks | string handling |
| func | 20000 calls of a function that returns through a global variable (no fork) | fair call cost |
| funcsub | 2000 calls through `$(f)` (sh only) | the fork-per-call way; this is the row the shellarena "functions" win comes from |
| spawn | 300 times `/bin/true` | cost of starting an external program |
| pipe | 100 times `printf x \| cat >/dev/null` | pipeline setup |
| glob | `/tmp/g/*` over 2000 files, 10 times | glob |

Rules: a shell is timed only if its output equals dash's for that workload (a fast wrong answer is not a win; mksh
fails arith, func and funcsub because its arithmetic is 32-bit). fish runs with `--no-config --private`. Numbers are
mean ± stddev in ms over the runs given, in a 2-vCPU VM with KVM; the CPU is the host's, so it is named in the output.
What is NOT measured: interactive use, big scripts, startup with a real rc file, Windows, macOS.

## Result, 2026-12-13 (one run: 15 runs after 3 warmups per cell; i7-8700, 2 vCPU VM, kernel 6.12.117)

Full table: `results-2026-12-13.txt`. Ratio to dash, below 1 is faster (mean):

| workload | bash | ksh | zsh | busybox | fish | blood |
|---|---|---|---|---|---|---|
| empty (ms: dash 0.6) | 1.37 | 1.32 | 2.47 | 0.98 | 2.47 | 0.92 |
| arith (dash 108 ms) | 2.99 | 1.33 | 2.61 | 1.59 | 62.5 | **0.30** |
| strings (dash 75 ms) | 2.49 | **0.75** | 3.40 | 1.64 | 46.3 | **0.34** |
| func, no fork (dash 58 ms) | 4.65 | 1.76 | 6.34 | 1.40 | 50.6 | **0.50** |
| funcsub `$(f)` (dash 402 ms) | 1.84 | **0.07** | 1.72 | 0.97 | - | - |
| spawn (dash 115 ms) | 1.62 | 1.27 | 1.62 | 1.23 | 1.18 | 1.37 |
| pipe (dash 62 ms) | 1.29 | 1.02 | 1.36 | 1.02 | 1.05 | 1.09 |
| glob (dash 10 ms) | 3.34 | 1.94 | 2.61 | 1.84 | 88.7 | 4.47 |

What it says (measured, one run):
- Startup: dash, busybox and blood tie at about 0.6 ms. bash is 0.8, zsh and fish 1.5.
- blood is 2 to 3 times faster than dash on pure loops (arithmetic, strings, in-process calls). That is more than shellarena
  showed (there blood tied dash at 10000 rounds, where startup dominates). It is slower than dash on spawn (1.4x) and
  clearly slower on glob (4.5x), and equal on pipelines.
- dash is the fastest at starting external programs: about 0.38 ms per `/bin/true`. Nothing beats it by much, so
  "fastest" there means matching dash, not beating it.
- The shellarena "functions" win is the `$(f)` row: ksh93 is 14 times faster than dash there because it does not fork
  for command substitution, and blood is not in that row at all (it has no `$(f)` form, it calls in-process, which is the
  `func` row).
- mksh is excluded from three rows: its arithmetic is 32-bit and the answer is wrong. fish is 50 to 90 times slower
  than dash on loops and glob; it is not a scripting-speed shell.

Not to over-read: one run, 15 samples, dash stddev up to 15 percent on some rows; a 2-vCPU VM; one CPU; loops of 20000
to 50000 rounds only. The report prints a few CHECK lines twice (cause not looked for).

## What bleed has to beat (targets, from this table)

- startup: not above 0.7 ms.
- loops and calls: at least as fast as blood (0.3 to 0.5 of dash).
- spawn and pipe: within 5 percent of dash (use posix_spawn or vfork, no fork of a big process).
- glob: not slower than dash by more than 2x (blood is 4.5x).
- `$(f)` style capture: no fork when the callee is a function or builtin (the ksh93 trick).
