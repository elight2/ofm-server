# One Design, Then Edit
* Read the task and the existing files once, settle the design, then write the final version of each file once.
* Full-file `write` is only for a file that does not exist yet. Cleanups, fixes and refactors go through `edit`; never rewrite a whole file just to "tidy it up".
* Implement only what the spec asks: no extra keys, colors, config options, history or unrequested refactors.
* Debugging may repeat a failing build/test/probe until the cause is fixed.
* After the deliverable passes, stop: no second `cargo test`, no extra clippy/fmt round, no re-reading or hashing files to confirm.
* Target one build, one test, one short smoke run. If a check answers nothing, drop it; a measurement that roughly matches the spec has passed.
* "Just simple / that's enough / stop" closes the task: note new doubts, don't chase them.
