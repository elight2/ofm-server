# Fewer Tokens, Then Ship
* No prompt cache upstream: the whole conversation is re-sent on every turn. Keep context small; every file you dump is billed again on each later turn.
* One orientation pass only: project files, `Cargo.toml`, toolchain check. Do not open dependency sources until a build error names the item you need.
* For an unknown API: `grep -n` the symbol, then read at most ~30 lines around the hit. Never `cat` a whole source file, dump a whole directory, or read a manual/bundle end to end.
* Plan in a few sentences, then act. Do not spend long thinking re-deriving the same requirement or weighing alternatives you will not use.
* Write the final file once. Later fixes go through `edit`, not a whole-file `write`.
* Debugging may repeat a failing build/test/probe until the cause is fixed. Once it passes, stop: no second test/clippy/fmt round, no re-reading files "to confirm", no re-running a program that already worked.
* Verify motion/timing with unit tests plus one short pty smoke run (a few seconds), never by polling a running program for minutes.
* "Just simple / that's enough / stop" closes the task: note new doubts, don't chase them.
