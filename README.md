# bleed

A shell where a script is one transaction. It is checked before it starts: a script that could destroy data without saying
where is refused, and when a step fails everything that finished is undone, newest first.

Status: **a first version, std only.** `src/` has the parser, the checker, the evaluator, the journal and the runner;
`cargo test` runs 34 tests, 90 of them script cases. What is described below is what is built.

## Build and use

```sh
cargo build --release          # Rust 2024 edition, no dependencies
bleed check FILE               # parse and check only; prints "FILE: ok" or the problems
bleed run FILE                 # check, then run as one transaction
bleed run --allow-irreversible FILE
```

Exit codes: 0 done, 1 failed and rolled back, 2 the script was refused (syntax or checker), 3 failed and the rollback is
incomplete. A step that cannot be undone is refused unless `--allow-irreversible` is given.

## An example

`tests/cases/redirect_rollback.bl`: every command is declared first, writes happen inside a named step, and the scope says
which folder the script may touch.

```
use cmd printf pure
use cmd false pure
scope "./work"
step "overwrite" {
    printf 'changed\n' > ./work/a.txt
    printf 'more\n' >> ./work/keep.txt
    printf 'fresh\n' > ./work/fresh.txt
    false
}
```

The last command fails, so the run exits with 1 and `work/` is as it was before: `a.txt` and `keep.txt` have their old text and
`fresh.txt` is gone.

## What v0 does

- There are no built-in commands. `echo`, `cat`, `printf` and the rest are programs a script declares first with
  `use cmd NAME pure`.
- `fs.write`, `fs.remove`, `fs.mkdir`, a redirect to a file and any program that is not `pure` must be inside a step. The
  first four are undone by the journal; an impure program needs an `undo { }` block or `irreversible "why"`.
- Rollback order: the failing step first, then every finished step, newest first. A failing undo does not stop the rest; the
  run then ends with exit code 3 and says what is left.

The exact rules are in [docs/v0.md](docs/v0.md).

## Tests

```sh
cargo test                     # unit tests, and every tests/cases/NAME.bl in a fresh folder
```

Each case has the script and files beside it that say what is expected: `.out`, `.rc`, `.err`, `.after`, `.flags`. The
shells the design is compared with run in a box (`test/shells`), which is optional and needs a container or a virtual machine.

## Not built yet

There are no loops, and no translation of other shells' scripts. The code uses Unix-only calls, so it builds for Linux, not Windows. See [TODO.md](TODO.md).

## Licence

MIT, see [LICENSE](LICENSE).
