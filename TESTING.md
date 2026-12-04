# Testing strategy

`ini-edit` follows the layered testing ideas described in
[How SQLite Is Tested](https://sqlite.org/testing.html), adapted to a small,
pure, in-memory Rust library.

## Required coverage

Production code is measured separately from test implementation code. Unit
tests still run and exercise private invariants, but their bodies use
`#[coverage(off)]` while coverage instrumentation is active.

The coverage jobs execute one instrumented library test binary. Running every
integration-test binary in one LLVM report would compile the library once per
binary and count duplicate, unexecuted monomorphizations rather than additional
production behavior.

CI requires these thresholds; exact counts grow as production code changes:

| Metric | Covered |
|---|---:|
| Functions | 100% |
| Instantiations | 100% |
| Lines | 100% |
| Regions | 100% |
| Branches | 100% |
| MC/DC conditions | 100% |

MC/DC is measured on `nightly-2025-08-08`, the one toolchain that CI pins
besides the minimum supported Rust version: rustc removed its MC/DC
instrumentation on that day
([rust-lang/rust#144999](https://github.com/rust-lang/rust/pull/144999)), so
no later nightly can measure it. The other source and branch measurements use
the latest nightly. Compiler versions produce slightly different region
counts, so CI requires 100% independently in each report.

`cargo llvm-cov --lib` builds every dev-dependency for the library's unit
tests, so the MC/DC job compiles them all with that 2025 nightly. Every
dev-dependency, and every update of one, must build there as well as on the
minimum supported Rust version. Criterion's zerocopy did not build on
nightly-2025-06-01, the MC/DC nightly at the time: it used AVX-512 types that
this nightly had not stabilized yet, so the benchmark now has a std-only
harness.

Run the same measurements locally:

```sh
cargo +nightly llvm-cov --lib --all-features
cargo +nightly llvm-cov --lib --all-features --branch
cargo +nightly-2025-08-08 llvm-cov --lib --all-features --mcdc
```

Before switching between the two nightlies, delete `target/llvm-cov-target`
or run `cargo llvm-cov clean` without `--workspace`. The two nightlies' cargo
put the instrumented test binary in different directories, so
`cargo llvm-cov clean --workspace`, and the partial clean that every
`cargo llvm-cov` run starts with, leave the other nightly's binary in place.
The report then also counts that binary's copy of the code, which never ran,
and falls below 100%. CI is not affected, because each job starts from a clean
checkout.

## Editor guarantees

Every editor test layer checks the guarantees the `editor` module documents.
After every call, successful or not, the editor's tree equals a parse of its
text with its parser options (C1); a call that returns `Err` leaves the text
and the tree unchanged (C2); a successful call changes only the bytes it
documents, so an insertion adds one contiguous run of bytes and a removal
deletes one (C3); and no caller input makes the editor panic (C4). Debug builds
also check inside the editor, after every edit, that C1 holds and that the edit
added or removed exactly the body lines it documents, so every debug test,
coverage run, mutation run, and fuzz build checks them.

The editor's unit tests also check C2 and C3 on the tree itself. A refused
call leaves the very same tree, not an equal copy. A successful one builds a
new tree that shares every line and section it does not touch with the old
one, and the tests list, for each kind of edit, which nodes it keeps.

`editor::tests::size_recovery` sweeps the byte limit from the initial document's size to the
completed document's size. It repeats each refused edit, checks the predicted byte count and tree
identity, frees space by deleting another entry, and retries on the same editor. Each step must
produce the handwritten bytes. This adapts SQLite's practice of varying where a failure occurs
and TigerBeetle's check that work can finish once faults clear. [SQLite anomaly tests][anomalies]
and [TigerBeetle simulation testing][vopr] describe these techniques.

[anomalies]: https://sqlite.org/testing.html#anomaly_testing
[vopr]: https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md

## Independent test layers

- Unit tests cover internal lexer, parser, AST, and editor invariants.
- Integration and snapshot tests exercise only the public API.
- Differential tests generate 1,024 documents in the shared INI subset and
  compare their values and sections against a separate model, `rust-ini`, and
  `configparser`, including all four `ini-edit` parser-option combinations.
  Dialect-specific quotes, escapes, duplicate keys, continuations, and inline
  comments stay outside that comparison so expected dialect differences do
  not become false bug reports.
- Real-world fixtures cover AWS, Git, Gitea, MySQL, PHP, and systemd syntax.
- The typed AST reads a node's children from its green node, because rowan
  0.17's child iterators build a cursor for every child they step over. An
  equivalence oracle, `tests/support/ast_reads.rs`, keeps the accessors'
  former cursor walks as its reference: every accessor of every node must
  return the same strings and flags, and the very nodes and tokens (same
  parent, index, kind, and range). It checks every fixture under all four
  parser-option combinations, the 1,024 differential documents, every input of
  the round-trip oracle (the bounded exhaustive inputs and every round-trip
  fuzz input), and 100,000 random trees that no parser makes: every kind,
  children in any order, and empty tokens and nodes, which share a range with
  their empty siblings. The corruption shards leave it out, because it would
  make their 16 million parses take half as long again.
- As in SQLite's malformed-database tests, the fixtures are also corrupted one
  change at a time. Every character of every fixture is deleted, replaced by
  each other character of a 14-character alphabet (CR, LF, every delimiter,
  space, tab, a key character, `é`, and U+FEFF), and has each alphabet
  character inserted before it (and after the last one). Each of the
  3,985,991 corrupted documents is parsed under all four parser-option
  combinations. It must be lossless, keep one node per line (an entry whose
  value continues over several physical lines is one line), and report
  diagnostics in order at character boundaries, at most one per position and
  worded without internal names. Its diagnostics must
  also depend only on the text before them, on both sides of the edit: those
  before the edited line are exactly the diagnostics of parsing the unchanged
  lines before it, and dropping the lines after the edited line keeps every
  diagnostic up to its end. The five small fixtures are corrupted whole. The
  129 KB Gitea example keeps four lines on either side of each edit, because
  corrupting all of it would parse half a terabyte per option set. Most edits
  land in comments, values, or whitespace: 442,328 of the documents (11%)
  report other diagnostic messages than the unchanged text under some option
  set. Ordinary tests run a sample of 5,332 documents, with one line of
  context: every deletion, and every inserted or substituted CR, in the
  systemd unit, which has a continued value, and every deletion in the Git
  configuration, where deleting a `#` turns the comment above a section
  header into a key.
- Boundary decision tables vary line endings, separators, whitespace, comments,
  malformed input, empty input, unterminated input, and editor indices.
- As SQLite tests the edges of its defined limits, unit tests check both sides
  of the input size limit, `MAX_INPUT_LEN` (`u32::MAX` bytes, the range of
  rowan's `TextSize`). `parse_with` asserts a predicate on the input length
  before it lexes. Without allocating, tests check that the predicate accepts
  `MAX_INPUT_LEN` bytes, refuses one byte more, and agrees with rowan's own
  `TextSize` conversion on both sides. On 32-bit targets no length is past the
  limit, so only the agreement test runs there. On 64-bit Linux, one more test
  parses an input one byte past the limit and expects the assertion's
  message. Linux backs a large zeroed allocation with the shared zero page
  until it is written, so that 4 GiB input costs about a second of UTF-8
  validation and a few MiB of memory. The test checks the predicate first, so
  that a broken predicate fails it at once instead of lexing 4 GiB.
- Regression tests preserve every previously discovered bug.
- An independent ordered-entry model exhausts short edit sequences and checks
  both the live AST and the reparsed output after every operation. Following
  [TigerStyle's paired assertions][TigerStyle], successful serialization alone
  is not evidence that edits preserved meaning.
- Mutation testing requires zero surviving source mutations. A mutation that
  stops a lexer or parser loop from advancing fails that loop's progress
  assertion at once (see [Assertions](#assertions)), so a timeout in the lexer
  or parser points to a loop without one and is worth investigating.
  CI prints caught mutations as well as timeouts and publishes a count table
  in the job summary. Without `--caught`, cargo-mutants hides ordinary test
  failures, which can make a healthy run appear to consist only of timeouts.
- Six libFuzzer targets independently stress round trips, arbitrary editor
  input (see the hostile-input oracle below), and arbitrary editor operation
  sequences: every public method of `Editor`, `SectionEditor`, and
  `EntryEditor` with arbitrary strings, positions, and ranges, each call
  checked for C1, C2, C3, and the same result, text, and tree on an editor
  reopened before it, plus the identity property of empty insertions.
  `cargo fuzz` builds them with AddressSanitizer, debug assertions, and
  overflow checks, and libFuzzer checks for leaks with LeakSanitizer.
  The round-trip target also requires every line, including malformed ones,
  to be exactly one node that owns only its own terminator, because editor
  positions address those nodes; line breaks may occur only in line break
  tokens and, after a continuation backslash, in values. Its diagnostics must
  depend only on the text before them: parsing the input without its last
  line reports exactly the diagnostics that precede that line. A final line
  break belongs to the last line, so a file that ends with one still loses a
  line.
  The reload target applies the same edits with and without reopening
  the document between operations, comparing results, output, and complete
  syntax trees. Its shared oracle also runs every pair of its 25 operations on
  12 documents (7,500 sequences) in normal tests, malformed, CR-only, and
  mixed CR/LF documents included; an `#[ignore]` test runs every triple
  (see below).
  Every target is a thin wrapper around a `check(&[u8])` oracle in
  `tests/support/`, so ordinary tests compile, lint, and run the same code,
  and every committed fuzz input is replayed in each `cargo test` (see
  [Fuzz corpus and reproducibility](#fuzz-corpus-and-reproducibility)).
- An independent identity-based model checks up to 128 edits per fuzz input.
  It tracks duplicate keys, continued values, bare keys, entries addressed by
  position and by key, and immutable file snapshots across deletion and
  recreation; hostile keys and values must be refused with the model
  unchanged. Every step checks live values, reparsed values, the complete
  syntax tree, and saved views. Ordinary tests also run 24 deterministic
  sequences of 32 edits across parsing and spacing options.
- A bidirectional hostile-input oracle renders hostile strings at ten sites
  (keys, values, section names, raw lines) of hostile documents by string
  concatenation, and decides from a full parse of that text whether a reader
  would read the edit back. The editor must accept exactly those edits and
  write exactly the reference's bytes. Normal tests run 8,736 cases: every
  string of up to two of ten pieces, in five documents, under two option sets.
  `#[ignore]` tests run every string of up to two, and of up to three, of all
  16 pieces, in 14 documents, under every option set and spacing (see below).
  The `inputs` fuzz target writes one arbitrary string of up to 256 bytes at
  every site of one of those documents, under fuzzed parser options and
  spacing; fuzzed `Exact` whitespace must be refused exactly when it is more
  than spaces and tabs.
  A random walk applies hostile operations to hostile documents with the same
  per-call checks as the editor fuzz target: 300 documents of 12 steps in
  normal tests, and 60,000 in an `#[ignore]` test.
- The grammar the `editor` module documents for keys, values, section names,
  and separator spacing is also written as plain predicates, one per sentence
  of the documentation, which a test requires to be there verbatim. For every
  string of up to two of the 16 pieces and `λ` (272 strings), under all four
  option sets, each predicate must agree with what `append_entry` (key and
  value), `set` (value), `section_or_insert` (name), and `Whitespace::new`
  accept, so the documentation and the behavior cannot drift apart. An
  `#[ignore]` test does the same for up to three pieces (4,336 strings).
- A generated-document model constructs source text and expected meaning
  together, without parsing to obtain the expected result. It varies section
  and key names, duplicates, Unicode, BOMs, separators, indentation, comments,
  line endings, continuations, and missing final newlines. Nine edit operations
  check the entire output byte for byte, including all untouched text, and
  compare live/reparsed values and syntax trees. Appended entries must use the
  first line break in the document, predicted from the model's own text.
  Normal tests run 216 cases
  covering all operations, spacing policies, and parser options; the
  `generated_edits` fuzz target explores more documents using the same oracle.
  Deleting a line between a CR line break and an LF blank line keeps every
  byte; the editor's tree then reads the two as one CRLF, as a reader does.
- Bounded exhaustive tests enumerate all 41,371 strings of zero through four
  scalars from a 14-character alphabet containing delimiters, whitespace,
  Unicode, and a BOM. Every input runs through all four parser-option
  combinations and through the round-trip fuzz oracle. Checks include
  losslessness, token partitioning, one node per line (a continued entry is
  one line), diagnostic boundaries/locations (a leading BOM is not a
  column), a rendered caret under its column (tabs included), diagnostics
  that do not change when the last line is removed, and an independent
  semantic expectation for a restricted single-line subset.
- Large-input tests exercise a 4 MiB value, large Unicode identifiers,
  32,768 continuations, and 65,536 malformed lines. A separate Linux child
  process measures CPU time and peak RSS for growing entry lists, errors,
  continuations, and values. Broad growth bounds catch gross superlinear
  regressions; they are not a proof of complexity or an absolute latency SLA.
- Stable tests and doctests run on Linux, macOS, and Windows, and on 32-bit
  Linux.

The bounded exhaustive test, the corruption shards, the large-input tests,
and the editor's extended oracles are ignored in ordinary test runs and
mutation testing; the corruption sample runs in both. The `extended-tests` CI
job runs them explicitly and saves the CPU/memory measurements as an artifact.
It builds them with the `release-checked` profile of `Cargo.toml`: release
speed with the checks of a debug build, which a plain release build compiles
out: `debug_assert!`, code under `cfg(debug_assertions)` (among it the
editor's reparse after every edit), and arithmetic overflow checks. A failed
check panics and fails its test. The scaling probe is built with the release
profile as it ships, so that its timings measure the shipped code:

```sh
cargo test --profile release-checked --test exhaustive_parser --test stress -- --include-ignored
cargo test --profile release-checked --test fuzz_regressions -- --ignored
cargo build --release --example scaling_probe
python3 .github/scripts/check_scaling.py
```

The editor's extended oracles in `tests/fuzz_regressions.rs` are the reload
triples (187,500 sequences), the full two- and three-piece hostile-input
products (391,680 and 5,850,720 cases), a random walk over 60,000 seeds of 12
steps, and the grammar over three pieces. Run alone with that profile on a
developer machine on 2026-10-23, they took 19, 9, 128, 17, and 0.6 seconds. On
four test threads, `--test fuzz_regressions -- --ignored` therefore takes about
as long as the three-piece products. Run them before changing the editor.

The extended job also runs a [TigerBeetle-style swarm][swarm]. Each of 256 documents draws four
edit operations with replacement and uses that mix for 48 steps. This exercises repeated edits
and histories in which some operations never occur. Choosing a target can still create a section.
CI starts the run with the first 16 hex digits of the tested commit. On a failure the test prints
the seed of the individual document. At the same commit, use that seed to run the failing walk
first. Without the variable, the swarm starts at zero.

```sh
INI_EDIT_SWARM_SEED=0123456789abcdef cargo test --locked --profile release-checked \
  --test fuzz_regressions editor_swarm -- --ignored --exact
```

[swarm]: https://github.com/tigerbeetle/tigerbeetle/blob/main/src/stdx/testing/fuzz.zig

The corruption test runs as eight tests, `corruption::shard_0` through
`corruption::shard_7`. Each one corrupts every eighth line of every fixture, so
the shards cost about the same and the test harness runs them in parallel. With
four test threads they take about a minute in release mode. Each shard asserts
how many documents it corrupted, and the ordinary test
`corruption::every_line_is_corrupted` counts the edits of every line, without
making them, to check those numbers and their total of 3,985,991. A shard that
skipped a line would therefore fail.

The scaling script uses three fresh processes at each size, compares median
CPU/RSS measurements, and terminates an individual probe after 45 seconds.
It uses per-child resource accounting so time waiting for another process to
use the CPU is excluded.

A growth ratio cannot see a parser that needs twice the memory at every size,
so three dense workloads also have an absolute bound on one parse of their
largest input: 4 MiB of blank lines, and 2 MiB each of lines holding only `=`
(an error with its own message every two bytes) and of `[]x` lines (a section
and two errors every four bytes). The check uses one parse in a fresh process
because parsing again in the same process reuses a fragmented heap: at some
sizes, eight parses of `=` lines peak 50% higher than one.

Measured that way on Linux x86-64, with the input string included, one parse
peaks at 66 bytes of RSS per input byte for blank lines, 85 for `=` lines, and
108 for `[]x` lines. No line of up to three characters drawn from `[]=:;#\`, a
letter, space, tab, and CR needs more, with any parse options. The next
densest are lines such as `a ` (92, where bare keys are not allowed); `[`
lines need 85, as `=` lines do. Short valid lines such as `a=` or `[a]` need
about 70, `k=v` lines 59, and entries such as `key1=value1` 25. The bounds are
128 bytes per input byte for `=` and `[]x` lines, the sizing rule below, and
96 for blank lines, each plus 4 MiB, twice what the probe needs for a one-unit
input. A regression that doubles the memory of a line takes the three
workloads to 130, 169, and 213, at least 30% above their bounds, so the check
fails.

`parse` frees the lexer's tokens and the tree builder's buffers before it
returns, but the returned `Parse` keeps the tree and every diagnostic, each
with its own message string. A `Parse` that stays alive holds 16 bytes per
input byte for blank lines (a quarter of the peak), 28 for `k=v` lines, 48 for
`=` or `[` lines, and 76 for `[]x` lines (seven tenths of the peak). To parse
untrusted input, allow about 128 bytes of memory per input byte while `parse`
runs, and up to 1.5 times that in a process that parses many documents. A
`Parse` that the caller keeps holds up to 76 bytes per input byte, the most
found, for as long as it lives.

Distinct-entry measurements use 65,536, 131,072, and 262,144 entries. Smaller
16K–64K windows showed steep growth in the unchanged parser that varied across
CI runners and produced a false alarm on the same source tree. The larger
window checks sustained growth with the same ratio bound; other workload
families use 16,384, 32,768, and 65,536 units.

`benches/parse.rs` times parsing, traversal and edits, and the same parses and
edits in `rust-ini` and `configparser`, set up as in the differential tests,
with a std-only harness. `cargo bench --bench parse` prints the median time of
one call for each case. Filters, `--skip`, `--exact` and `--ignored` select
cases as in libtest, and `--list` lists them: `-- compare` times the
comparisons, and `-- --skip malformed` every case but the malformed ones.
libtest's other options change nothing, and any other option is an error, as
in libtest. The timings are for comparisons by hand and gate nothing: the
scaling probe is the performance check. Every `cargo test --all-targets` runs
each case once, so the benchmark keeps compiling and running.

## Assertions

The lexer and the parser check their own invariants, following TigerStyle
("assert all function arguments and return values, pre/postconditions and
invariants") and SQLite's use of `assert()` for "function preconditions and
postconditions and loop invariants". A broken invariant panics where it is
detected; it never gets a silent fallback. These assertions play the role of
SQLite's `ALWAYS()` and `NEVER()`, on top of what each test layer's own oracle
compares.

Which of them a run checks depends on its build; the tiers are listed below.
Every build checks the always-on `assert!`s. Debug test runs, coverage,
cargo-mutants and the fuzz targets also check the `debug_assert!`s and the
O(document) checks, and Miri checks all but the O(document) ones. The
`extended-tests` CI job builds the bounded exhaustive inputs, the corruption
shards, the large-input tests and the editor's extended oracles with the
`release-checked` profile, so it checks every tier at release speed. A plain
`--release` build, such as the `check` job's release test run, checks only the
always-on tier. The last item below shows the extended commands.

`parse_with` pairs its postconditions with the lexer's checks: every token is
consumed once, and the offsets and the tree cover exactly the input. In debug
builds it also runs `debug_assert_line_nodes`, which checks that every
physical line is one node owning only its own line break; `Editor::finish`
and `Editor::file` check the same invariant on the edited tree. Between
those, the stateful and generated-edit models compare the live green tree
with a fresh parse after every edit, which implies the invariant for every
edit they make.

- O(1) checks use `assert!` and stay on in release builds: loop progress,
  non-empty tokens, the shape of tokens and lines, and the precondition and
  postconditions of `parse_with`. The precondition, an input of at most
  `MAX_INPUT_LEN` bytes, comes before lexing, so a longer input panics at once
  and the same way in every build. Unchecked, it would be lexed in full before
  rowan's `u32` lengths overflowed.
- On the per-line or per-token hot path, a check that only restates what is
  already established uses `debug_assert!`: the first character a line was
  dispatched on, whitespace that was just eaten, or, in `Parser::bump`, the
  non-empty token that the lexer's always-on check guarantees. As `assert!`,
  the lexer's five such checks cost about 15% of release lexing time on short
  lines, and the parser's token check 2% to 9% of parse time.
- Checks that read the document again, such as summing the token lengths,
  scanning each token for line breaks, or comparing the tree's text with the
  input, are compiled only under `#[cfg(all(debug_assertions, not(miri)))]`.
  Debug tests, coverage, cargo-mutants, cargo-fuzz (which enables debug
  assertions by default) and builds with the `release-checked` profile run
  them. Miri looks for undefined behavior, not logic errors, and skipping them
  keeps its run time from multiplying.
- Every loop that consumes input has a fixed upper bound or asserts that each
  iteration advances, so a step that stops advancing panics at once instead of
  hanging.
- Assertion conditions contain no `&&` or `||`. Coverage counts each operand
  as a branch, and the failing side never runs. Split `assert!(a && b)` into
  `assert!(a); assert!(b);`, and write an implication as
  `if !a { assert!(b); }`, whose arms ordinary inputs both exercise.
- Runtime assertions carry no message. The MC/DC toolchain counts a message,
  even a string literal, as a region that runs only on failure. A comment
  above the assertion explains it; `assert!` reports its condition and
  `assert_eq!` both values. A message is fine where a `should_panic` test trips
  the assertion, as in `kind_from_raw` and the input size precondition of
  `parse_with`.
- Assertions stay inline, never in a helper fn. The helper's "replace with
  ()" mutant would delete the check, and a helper that wraps a loop step would
  turn that mutant into a hang.
- A compile-time proof keeps its whole computation inside `assert!`, because
  cargo-mutants does not mutate macro arguments: a mutated loop in a `const`
  block can make the proof vacuous and still compile.
- A checker fn or a bound counter gets a `#[should_panic(expected = ...)]`
  test that trips it; otherwise its mutants survive. So does a precondition
  that a test can break by calling the function directly, so that deleting the
  assertion fails a test. A test of a debug-only check carries the same `cfg`:
  `cargo test --release` drops the check, so the test would fail, or would not
  compile if it calls a debug-only fn.
- A `should_panic` test that reaches its assertion through a generic fn also
  runs that fn's other paths. The MC/DC job's llvm-cov reports a generic fn by
  its best single instantiation, not by the union of its instantiations.
- A `pub` fn whose assertions check internal invariants carries
  `#[expect(clippy::missing_panics_doc, reason = ...)]`. A panic that a caller
  can cause gets a `# Panics` section instead.
- A predicate that lexes caller text lexes it in a mid-document position, so
  that the leading-BOM rule cannot apply to it.
- `--release` compiles out the debug-only checks. The `release-checked`
  profile of `Cargo.toml` keeps them and the overflow checks at release speed.
  The `extended-tests` job runs the exhaustive, corruption and large-input
  suites and the editor's extended oracles with it:

  ```sh
  cargo test --profile release-checked --test exhaustive_parser --test stress -- --include-ignored
  cargo test --profile release-checked --test fuzz_regressions -- --ignored
  ```

## Fuzz corpus and reproducibility

`tests/fuzz_regressions/<target>/` holds committed fuzz inputs: the
`cargo fuzz cmin` minimization of the learned corpus plus every crash and
timeout reproducer. Like SQLite's fuzzcheck, `tests/fuzz_regressions.rs` runs
each file through its target's oracle in every `cargo test`, so past findings
are checked on every platform and on the MSRV without nightly or libFuzzer.
An input fails if it panics or runs for more than 10 seconds, the timeout CI
fuzzes with, and the failure names the input file. The current 4,799 inputs
(168 KiB) replay in a few seconds in a debug build. The test also fails if a
fuzz target lacks committed inputs or a replay test. The same test binary runs
the fixed sweeps of the shared oracles, because cargo-mutants rebuilds every
test binary for every mutant. The published package excludes the inputs, this
test, and the oracles that only it and the fuzz targets use.

A fuzz-found bug is fixed only when its reproducer is committed:

1. Minimize the crash or timeout input with the limits CI fuzzes with.
   `cargo fuzz tmin` sets no timeout of its own, and libFuzzer's default of
   1,200 seconds would never count a slow input as a failure:

   ```sh
   cargo +nightly fuzz tmin <target> fuzz/artifacts/<target>/<file> -- \
     -timeout=10 -rss_limit_mb=1024
   ```

2. In the pull request that fixes the bug, commit the minimized file to
   `tests/fuzz_regressions/<target>/` under a descriptive name such as
   `crash-empty-section-insert`, and add a named regression test that states
   the bug through the public API.
3. Check that the replay fails without the fix and passes with it.

Committed bytes mean whatever the target's decoder makes of them. When a
change to a target's input layout alters that meaning, refresh the minimized
inputs and re-create any reproducer that no longer reaches its bug. A libFuzzer
merge names its output files by their SHA-1, so a refresh replaces only the
40-hex-digit names and keeps every reproducer. Keep the directory under about
2 MB. Run this from the repository root; it also merges what local fuzzing
learned in `fuzz/corpus/<target>`, if anything. `cargo fuzz cmin` exits with
status 0 even when its merge fails, so the snippet runs the merge itself and
stops before deleting anything if the merge fails or keeps no input:

```sh
(
  set -eu
  target=editor_stateful max_len=515 # see the table of input lengths below
  committed=tests/fuzz_regressions/$target learned=fuzz/corpus/$target
  inputs=$(mktemp -d) merged=$(mktemp -d)
  trap 'rm -r "$inputs" "$merged"' EXIT
  # True for a merged input's name: 40 lowercase hex digits.
  is_hash() { case $1 in *[!0-9a-f]*) return 1 ;; esac; [ ${#1} -eq 40 ]; }
  for file in "$committed"/*; do
    if is_hash "${file##*/}"; then cp "$file" "$inputs/"; fi
  done
  mkdir -p "$learned"
  # libFuzzer merges every later directory into the first one.
  cargo +nightly fuzz run "$target" "$merged" "$inputs" "$learned" -- \
    -merge=1 -max_len="$max_len" -timeout=10 -rss_limit_mb=1024
  [ -n "$(ls "$merged")" ] # the merge kept at least one input
  for file in "$committed"/*; do
    if is_hash "${file##*/}"; then rm "$file"; fi
  done
  cp "$merged"/* "$committed/"
)
```

`.gitattributes` marks these files `binary`. Under the repository's
`text=auto eol=lf` default, Git would rewrite CRLF line endings in 27 of the
current inputs.

CI restores the learned corpus, then adds deterministic boundary cases,
real-world fixtures, and generated model seeds without deleting existing
inputs. Successful and failing campaigns on `main` save their corpus for
future runs; pull requests consume that cache but do not update the main
corpus. The cache key depends on no file, so dependency and lockfile updates
keep the learned corpus. GitHub may evict caches, so the reproducible seeds
remain useful.
Crash and timeout inputs are uploaded separately and retained for 90 days,
which is still finite: that is why reproducers must be committed.

Each fuzz input has a 10-second timeout and each target has a 1 GiB RSS limit.
Input lengths are bounded per target (`-max_len`):

| Target | Input | Bytes at most |
|---|---|---:|
| `round_trip`, `editor`, `editor_reparse` | a document or an operation sequence | 16,384 |
| `editor_stateful` | 3 header bytes and 128 operations of 4 bytes | 515 |
| `generated_edits` | selector bytes, then the bytes that generate a document | 4,096 |
| `inputs` | 2 selector bytes and up to three strings | 256 |

Local reproduction, also starting from the committed inputs (libFuzzer reads
every corpus directory but adds inputs to the first):

```sh
python3 .github/scripts/seed_fuzz_corpus.py
cargo +nightly fuzz run generated_edits fuzz/corpus/generated_edits \
  tests/fuzz_regressions/generated_edits -- \
  -max_len=4096 -max_total_time=120 -timeout=10 -rss_limit_mb=1024
# Replay a downloaded crash/timeout artifact:
cargo +nightly fuzz run generated_edits path/to/reproducer
```

## Style limits

[TigerStyle]'s limits are checked mechanically, so no review has to count:

- Clippy runs `all` and `pedantic` plus the extra lints in `Cargo.toml`, with
  `--deny warnings`, on the crate and on the fuzz crate, a separate workspace
  that repeats the `[lints]` tables. `clippy.toml` caps a function at 70 lines
  of code and 4 arguments, and `src/lib.rs` and `benches/parse.rs` refuse
  one-letter names in the library, its unit tests and the benchmark. An
  exception is an `#[expect]` with a reason, so it fails once it is no longer
  needed.
- `tests/style.rs`, part of every `cargo test`, caps every line of the Rust,
  TOML, YAML and Markdown files at 100 columns and every function at 70
  physical lines, comments and blank lines included. It reads only the paths
  in its `ROOTS` list, so a vendored dependency, a nested clone or scratch
  notes never fail it: add a new top-level file there. It skips the listed
  paths that the published crate leaves out, so it passes there too. It skips
  `CHANGELOG.md`, which release-plz writes; fixtures, snapshots and fuzz
  inputs; Markdown table rows and link definitions; and lines that
  cargo-mutants has mutated, so that it never counts a mutant as caught.
  `LONG_FUNCTIONS` lists the functions of files that another change is
  rewriting; an entry that is no longer needed fails. The function scan does
  not lex Rust: a line in a multi-line string that starts with `}` at the
  function's indentation ends it early, so the function is measured short.
- Doctests compile with `deny(warnings)`. When a new toolchain adds a warning
  to an example, `cargo test --doc` fails on stable or on the MSRV: fix the
  example in the pull request that sees it, instead of allowing the warning.

## As-delivered and dynamic checks

Coverage is a meta-test of the test suite, not a substitute for testing the
shipping configuration. CI separately runs the complete suite on stable Rust
in debug and release modes, on the minimum supported Rust version, and on
macOS and Windows. `cargo test --all-targets` runs no doctests, so each of
these jobs also runs `cargo test --doc`.

The `i686` job runs the complete suite and the doctests natively on 32-bit x86
Linux, where `usize` and pointers are 32 bits wide. To run it on Debian or
Ubuntu:

```sh
sudo apt-get install gcc-multilib
rustup target add i686-unknown-linux-gnu
cargo test --target i686-unknown-linux-gnu --all-targets --all-features
cargo test --target i686-unknown-linux-gnu --doc --all-features
```

The `package` job tests the crate that `cargo publish` uploads rather than the
repository. First it compares the crate's file list with the repository: the
crate must contain every tracked file except the ones that only this
repository uses, and none of those. `package.exclude` in `Cargo.toml` leaves
them out, and the job keeps its own list of them, so a test or the data it
reads can leave the crate only through a change to both lists. Then the job
builds the `.crate` file with `cargo package`, extracts it outside the
checkout, and runs the shipped tests and doctests there, so a test fails if it
reads a file the crate leaves out, as the snapshot tests of 0.4.0 did. The
tests must build in an empty target directory: cargo dates every file in a
`.crate` 2006-07-24, so it treats an earlier build of the same version as up
to date and reruns its old test binaries. To build and test the packaged crate
locally:

```sh
dir=$(mktemp -d)
cargo package --locked --target-dir "$dir/target"
tar -xzf "$dir/target/package/ini-edit-<version>.crate" -C "$dir"
cd "$dir/ini-edit-<version>"
cargo test --locked --target-dir target --all-targets --all-features
cargo test --locked --target-dir target --doc --all-features
```

The `sanitizers` job runs the complete suite and the doctests under
AddressSanitizer and LeakSanitizer (`-Zsanitizer=address` on the latest
nightly). AddressSanitizer stops a test binary at the first out-of-bounds or
use-after-free access in the instrumented code, `rowan`'s unsafe code
included. LeakSanitizer fails a test binary that exits with memory
nothing can reach any more, such as a `rowan` tree that a forgotten handle
keeps alive. The fuzz targets already run under both, but only with the
oracles in `tests/support/`; this job adds every other test, among them the
unit, snapshot, real-world, differential, and editor tests.

Neither job rebuilds the standard library with the sanitizer (`-Zbuild-std`).
Generic code such as `Vec<T>` is compiled with the crate and checked; the
precompiled rest is checked only through the calls that AddressSanitizer
intercepts, such as `malloc`, `free`, and `memcpy`. AddressSanitizer checks no
aliasing rules either, so it does not replace the Stacked Borrows checks that
are disabled below.

To run the job locally, pass `--target`: with it, `RUSTFLAGS` reach only the
code under test and not the proc macros of the dev-dependencies, which `rustc`
refuses to build with a sanitizer. `allow_addr2line=1` lets a report name
source lines through binutils when `llvm-symbolizer` is not installed:

```sh
(
  export RUSTFLAGS=-Zsanitizer=address RUSTDOCFLAGS=-Zsanitizer=address
  export ASAN_OPTIONS=detect_leaks=1:allow_addr2line=1
  cargo +nightly test --target x86_64-unknown-linux-gnu --all-targets --all-features
  cargo +nightly test --target x86_64-unknown-linux-gnu --doc --all-features
)
```

The `thread-sanitizer` job plays the part of SQLite's `threadtest3`, its
stress test for threads that use SQLite at the same time. `tests/threads.rs`
relies on the promises of the crate documentation's Threads section. An editor
moves to another thread and is edited there. Eight threads share one editor
and one parse, read both, clone the parse and parse the text again. Eight
threads walk a snapshot of a tree while another thread edits the editor, whose
new trees share the snapshot's untouched nodes; the writer edits on until the
readers have let go of the snapshot, so the last of them frees it while the
writer still rebuilds trees from the nodes they share. Section and entry
handles move to another thread, and eight threads read each at once. Eight
threads edit editors of their own. Threads that share something start together
at a barrier and repeat their reads, so that they read at once: measured on
2026-10-24, all eight did in 88 of 90 debug runs of the handle and snapshot
tests, and at least five in the other two. Every result must equal the same
work done in one thread.

The job runs that binary and the library's unit tests under ThreadSanitizer
(`-Zsanitizer=thread` on the latest nightly), which reports two accesses to
the same memory from different threads, at least one a write, that no
synchronization orders, whether in this crate, in `rowan` or in the standard
library. A test binary in which it reports a race exits with status 66 after
its tests, which fails the step. `-Zbuild-std` rebuilds the standard library
with the sanitizer: `rustc` refuses to link sanitized code with the
precompiled one, and ThreadSanitizer sees only the atomics of instrumented
code. It does not model memory fences, so the standard library's `Arc`,
rebuilt with it, orders the free after the last decrement with an acquire load
instead, and `rowan`'s `Arc` (`arc.rs`) does so in every build: neither needs
a suppression, and the job has none. On 2026-10-23, with the nightly of
2026-10-22, it reported no race; the 296 unit tests took 28 seconds under it
on eight test threads, and `tests/threads.rs` a tenth of a second. To run the
job locally:

```sh
rustup component add rust-src --toolchain nightly
RUSTFLAGS=-Zsanitizer=thread cargo +nightly test -Zbuild-std \
  --target x86_64-unknown-linux-gnu --all-features --lib --test threads
```

The promises themselves are pinned at compile time. The first test in
`tests/threads.rs` requires every one of `Send`, `Sync`, `UnwindSafe` and
`RefUnwindSafe` that a public type has, so it fails to build without one, and
`src/auto_traits.rs` has a `compile_fail` doctest for every one that a type
lacks, so a change that adds or removes one fails a test. Only nightly rustdoc
checks that such a doctest fails with the error it names, E0277, the missing
trait: stable and the minimum supported version pass one that fails for any
reason, a misspelled path included. Each of these doctests therefore has a
compiling twin that names the same type and trait, so a wrong path fails on
every toolchain, and the nightly doctest run of the `sanitizers` job checks
the error code.

Miri runs all lexer unit tests and independent lexer/diagnostic contracts with
borrow checking enabled. These tests do not construct `rowan` trees. They run
on x86_64, on 32-bit `i686-unknown-linux-gnu`, and on big-endian
`s390x-unknown-linux-gnu`: Miri runs the code as compiled for the target it is
given, so neither target needs its hardware. Running the whole library on each
of them would repeat the full-library Miri run below once per target, so the
native `i686` job checks 32-bit for the whole suite, and big-endian runs only
the lexer and its contracts.

The full library suite also runs under Miri, with its Stacked Borrows
aliasing model disabled because `rowan` triggers the known upstream
[rowan issue #192](https://github.com/rust-analyzer/rowan/issues/192). Other
default Miri checks remain enabled, the data-race detector included.
`rowan 0.17.0` does not fix it. Measured on 2026-10-23 with
`nightly-2026-09-17` and with the nightly of 2026-10-22, library tests as
small as `parser::tests::empty` fail under Stacked Borrows and under Tree
Borrows, in rowan's `Arc` (`arc.rs`), where rowan turns a reference to a
green node back into an `Arc`. `rowan 0.16.1` and `0.18.0-alpha.2` fail the
same way, and the upstream pull requests that addressed it (#210 to #212)
were closed without merging. With Stacked Borrows disabled, the tests pass.
Full borrow checking therefore remains an explicit limitation, not a passing
guarantee.

Recheck the strict paths locally without `MIRIFLAGS` overrides. Miri builds
each target's standard library itself, so the targets need no `rustup target
add`:

```sh
for target in x86_64-unknown-linux-gnu i686-unknown-linux-gnu s390x-unknown-linux-gnu; do
  cargo +nightly miri test --target "$target" --lib lexer::tests::
  cargo +nightly miri test --target "$target" --test exhaustive_parser \
    lexer_and_diagnostic_contracts -- --exact
done
```

Clippy, rustdoc, and `cargo deny` cover static analysis, advisories
(including unsound and unmaintained crates), yanked packages, licenses,
duplicate dependencies, and unexpected dependency sources.

The full matrix also runs every Sunday. Scheduled fuzzing gives each target 15
minutes instead of the short pull-request smoke-test budget, and so does every
push to `main` whose version is not released yet (see the release checklist).

Allocation-failure, filesystem I/O-failure, and crash-recovery tests from
SQLite's strategy do not map directly to this crate: `ini-edit` performs no
persistent I/O, owns no allocator abstraction, and exposes no shared mutable
state. It starts no thread and holds no lock, so there is no mutex to assert
held, as SQLite's mutex asserts do; what threads share is `rowan`'s green
trees, which the `thread-sanitizer` job above checks. One unit test also reads
an editor from two threads and edits it in a third while the old tree is
walked; under Miri, the data-race detector checks rowan's atomic reference
counts there. Fuzzing malformed text and mutation sequences is the relevant
anomaly-testing layer here.

## Release checklist

CI publishes a version to crates.io only from a commit on which it ran every
item below and each one passed. Merging the release pull request pushes the
version bump to `main`, and the CI run for that push runs every job below on
the merged commit. Its `required` job waits for all of them, however they end,
and fails unless each one succeeded. Only after `required` succeeds, and only
on a push to `main`, does the `release` job run `release-plz release`. That
publishes the version in `Cargo.toml` unless its `v<version>` tag exists or
crates.io already has it, and creates the tag after the upload.

Until that tag exists, every push to `main` fuzzes each target for 15 minutes,
as on Sundays, instead of 60 seconds. The 15-minute campaigns of item 7
therefore run on the commit that `release` publishes, and the release waits
for them: it starts about 95 minutes after the merge, when `fuzz` ends.

A failed or cancelled job stops the release. If a job failed for a reason
outside the commit, such as a flaky runner, re-running the failed jobs of that
run retries the release; otherwise the push of the fix publishes the version,
after its own 15-minute campaigns.

`required` also checks the wiring that makes `release` wait for every gate. It
fails if a job in `ci.yml` other than `release` is missing from its `needs`,
if a job other than `release` needs it, if the `if:` of `release` is not the
one it expects, or if another workflow runs on pushes, where `release` cannot
wait for it. On a pull request, `required` is the one check that stands for
all the others. No branch rule requires it yet, so wait for it to pass before
merging.

1. Stable debug, stable release, doctests, rustdoc, and Clippy and formatting
   of the crate and of the fuzz crate (`check`), the stable tests and doctests
   on macOS and Windows (`macos-latest` and `windows-latest`), and on 32-bit
   Linux (`i686`).
2. MSRV tests and doctests (`msrv`).
3. 100% functions, instantiations, lines, regions, branches, and MC/DC
   (`coverage / branches (100%)` and `coverage / MC/DC (100%)`).
4. Full-suite Miri with the documented upstream workaround (`miri (1/4)`
   through `miri (4/4)`), strict Miri for lexer and diagnostic contracts on
   x86_64, 32-bit i686, and big-endian s390x (`miri-strict`), the complete
   suite under AddressSanitizer and LeakSanitizer (`sanitizers`), and the
   thread tests and unit tests under ThreadSanitizer (`thread-sanitizer`).
5. Dependency audit and policy checks (`dependencies`).
6. Full mutation test (`mutation (1/4)` through `mutation (4/4)`).
7. All six fuzz targets (`fuzz`), for 15 minutes each on the published
   commit, as on Sundays.
8. Bounded exhaustive, fixture corruption, and large-input tests and the
   editor's extended oracles, with debug assertions and overflow checks, and
   CPU/memory scaling tests (`extended-tests`).
9. A `fuzz/Cargo.lock` that matches the release version (`check`). `fuzz/` is
   a separate workspace, so the version bump does not reach its lockfile. The
   Release PR workflow commits
   `cargo update --manifest-path fuzz/Cargo.toml --package ini-edit` to the
   release pull request every time it opens or rewrites it. If that step
   fails, run the command and commit `fuzz/Cargo.lock` by hand.
10. The package check (`package`): the crate ships every tracked file except
    the repository-only ones, and its tests and doctests pass when run from
    the extracted `.crate` file.

[TigerStyle]: https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md
