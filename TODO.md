# TODO

Open items only; the long design notes are kept elsewhere.

- Loops (the parser has `if`/`else`/`then`, `case`, `let`, `mut`, but no `for` or `while`).
- Translate scripts from bash, zsh, fish, dash and PowerShell.
- Run on Windows and macOS (`check.rs` and `exec.rs` use `std::os::unix`).
- Benchmarks of a loop, glob, spawn and pipe workload (only startup was measured: 0.57 ms against dash 0.41 ms).
