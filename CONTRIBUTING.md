# Contributing to Lapwind

These ground rules apply to everyone working on Lapwind, people and AI assistants alike.

## 1. Keep the Rust toolchain clean

- **Stable Rust only.** No nightly toolchain and no nightly features. The repository's `rust-toolchain.toml` names the `stable` channel (not a fixed version, which would install a second toolchain), with only the `rustfmt` and `clippy` components.
- **No globally installed tools.** Nothing is added with `cargo install` or `rustup component add` / `rustup target add` without the maintainer's agreement. If a tool is agreed, it is recorded here, and removed when no longer needed.
- **No cross-compiling from Windows.** Linux builds are made on Linux (or in CI), so no extra targets or linkers are installed on development machines.
- **Few dependencies.** Each new crate needs a reason in its commit message, a permissive licence (MIT, Apache-2.0, BSD, Zlib or similar), and is preferred without heavy default features.
- **One workspace, one `target` folder.** All crates share one build folder, so nothing is built twice. Build output never goes anywhere else.

Agreed extra tools: none.

## 2. Build as little as possible

- **No rebuild per test.** A test binary is built once for a round of testing. Test settings (loads, speeds, temperatures, durations) are passed when it runs, by command-line options or a settings file, never by changing code.
- **Check, don't build, while editing.** Use `cargo check` (and `cargo clippy` before committing). These compile-check without producing programs.
- **One release build per milestone** or per hardware test round, not more.

## 3. Test only what changed, at milestones

- **Tests run at milestones:** the end of a development milestone, before a release, and before a hardware test round. Not after every change.
- **Only the changed parts are tested.** Run the tests of the crates or modules that changed since the last milestone (`cargo test -p <crate>`, or a name filter), plus any test whose risk the change could affect.
- **Hardware tests** (anything that writes to the embedded controller) run only with the maintainer's approval for that run, with the safety stops described in the test plan.

## 4. Every test guards against a named risk

A test exists only to guard against a risk that can be stated in one sentence: *what could go wrong, and what would happen*. Tests with no such risk are not written, and are deleted when found.

Each risk and its test are recorded in the test register, with two ratings.

**Likelihood** (risk rating):

| Rating | Meaning |
|---|---|
| 1 Low | No sign it happens; would need an unusual mistake |
| 2 Medium | Plausible, or unknown because untested |
| 3 High | Seen already, or expected without a guard |

**Impact:**

| Rating | Meaning |
|---|---|
| 1 Low | Annoyance: extra fan noise, a cosmetic fault, a setting to redo |
| 2 Medium | A feature fails or misbehaves, but the safety nets still hold |
| 3 High | Overheating, possible hardware harm, lost settings that cannot be recovered, or a safety net that fails |

**Score** = likelihood x impact (1 to 9).

**When to write a test** (proposed, open to change by the maintainer):

- Score 4 or more: write a test.
- Impact 3: always write a test, whatever the likelihood.
- Otherwise: record the risk as accepted, with the reason, and write no test.

**Register entry**, one row per test:

| Field | Content |
|---|---|
| ID | For example `T-EC-01` (area and number) |
| Risk | What could go wrong, and what would happen |
| Likelihood, Impact, Score | As above |
| Test | What the test does, and what counts as a pass |
| Kind | Unit, integration, hardware or manual |
| Covers | The crates or modules it depends on, so it is clear when a change affects it |
| Last run | Date, milestone and result |

The register lives in the project's test plan. Ratings are reviewed when a test fails, when a risk is seen in use, or when the code it covers is redesigned.

## 5. Licence of contributions

See the "License" section of the [README](README.md).
