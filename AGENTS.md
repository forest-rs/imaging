## Forest Engineering Tenets

These tenets govern all forest-rs projects. They are non-negotiable.

1. **We Build to Endure.** Systems that are difficult to outgrow, difficult to entangle, easy to reason about, easy to measure. Optimize for structural strength, not short-term applause.
2. **Modularity Is Power.** Every subsystem: narrow responsibility, minimal dependency surface, replaceable internals, stable API. Monoliths are a last resort.
3. **Incrementalism Everywhere.** Full rebuilds are failure modes. Deltas over rewrites. Patches over full uploads. Caches over recomputation. Budgeted work over spikes.
4. **Introspection Is Non-Optional.** If we cannot measure it, we cannot improve it. Every system exposes: time (CPU + GPU), memory (live + fragmentation), work units, bandwidth. Diagnostics are architecture.
5. **Explicit Over Implicit.** No hidden state. No invisible scheduling. No accidental lifetime behavior. No magical performance characteristics. Predictability is a feature.
6. **Long-Term > Short-Term.** Clean structure over clever shortcuts. Extensibility over demo velocity. Architectural leverage over temporary wins.
7. **Replaceability Is a Constraint.** Major subsystems tolerate different backends, techniques, allocators, platforms. If something cannot be replaced, it must be small and contained.
8. **Calm Interfaces.** Internal complexity may be aggressive. Public APIs must be calm: boring, obvious, stable, intentional.
9. **No Sacred Subsystems.** Refactor without attachment. Remove complexity when possible. Evolve forward.

## North Star

- Keep core crates small, predictable, and long-lived.
- Prefer simple, explicit designs over clever ones.
- Avoid dependency creep; keep compile times and surface area under control.
- Optimize for long-term architecture over short-term compatibility; it’s OK to break callers to get the right core shape.

## Branches, commits and pull requests

- Start each independent change on a topic branch from the current base. Keep unrelated work on separate branches. Use a separate worktree for concurrent work.
- Make each commit reviewable on its own. Include the implementation, tests and relevant rustdoc. Explain what changed and why. Leave routine verification details to CI.
- Keep history linear. Fold review fixes into the relevant commit. Prefer rebase merging, or squash when the PR forms one coherent change.
- Skip tickets, ADRs, plan files and work logs unless specifically requested.
- Keep local investigations and benchmark results under `.local-dev/`. Add it to the local exclude file reported by `git rev-parse --git-path info/exclude` and verify with `git check-ignore -v .local-dev/`.
- Delegate independent work when useful and authorized. Give each agent a narrow scope and review the combined result.

## Public contracts and ergonomics

- Write rustdoc for callers who have only the public types and documentation. Cover public types, functions and relevant fields and variants. Link the canonical entry points.
- Document defaults, units, coordinate spaces, ownership, reuse, fallback, partial output and error recovery wherever they affect callers. Prefer runnable examples that inspect typed results.
- Keep implementation invariants and their rationale next to the code. Update callers, examples and reference docs in the same change.
- Include migration guidance for breaking changes to published APIs in each affected crate's changelog. Unreleased APIs and archive formats can evolve directly. Update fixtures alongside format changes.
- Check consumer-facing changes with `$coral`. Try the normal workflow and a failure or partial result using only public documentation and types. Verify that a caller can identify the problem, recover and confirm the result.

## Rendering correctness

- Establish expected behavior from the drawing contract or applicable specification. For format adapters, check both the source format and Imaging's semantics.
- Preserve authored meaning until a backend needs to lower it. Prefer native operations when they preserve those semantics. Make unsupported behavior, approximations and fallbacks explicit.
- Preserve source context through recording, replay and backend errors. Keep invalid input distinguishable from a valid drawing that a backend cannot render.
- Treat agreement between renderers as evidence. When pixels differ, isolate the operation and explain which result the contract supports. Use a focused test or a small capture to reproduce the difference.
- Inspect visual diffs before accepting snapshots. Explain intentional pixel changes and the basis for any tolerance. If a discrepancy may be platform-specific, render the base revision under the same conditions.

## Core constraints and tests

- Use `#![no_std]` whenever practical. Use `alloc` and `hashbrown` for collections and keep `std` behind an explicit feature.
- Ask before adding a production dependency or introducing `unsafe`. Never rely on undefined behavior.
- Keep deterministic unit tests beside the implementation. Add regression coverage for behavior changes. Use `imaging_conformance` for shared semantic contracts and `imaging_snapshot_tests` for renderer behavior.
- Test capture fidelity and archive round trips in `imaging_scene_io`. Exercise user-facing capture workflows through `imaging_cli`.
- Keep standalone examples in `imaging_examples` and benchmarks in `imaging_wind_tunnel`. Keep their dependencies out of core crates.
- For performance-sensitive changes, compare representative workloads before and after. Verify equivalent output and measure allocations separately from elapsed time. Report regressions and uncertainty.

## Working styles

When a task clearly matches a role, invoke the corresponding skill. Treat a leading persona name such as `Alder:` as an explicit invocation.

- `$alder` owns architecture, boundaries and invariants, including ownership decisions that arise during integration.
- `$cedar` covers API ergonomics, naming, rustdoc and examples.
- `$coral` checks discovery, diagnostics, recovery and verification from a consumer's perspective.
- `$marten` reproduces bugs and adds regression tests.
- `$stoat` establishes benchmarks and measures performance and memory.
- `$wren` helps with clear explanations.
- `$badger` checks CI, feature combinations and workspace hygiene.
- `$otter` handles adapters and integration.
- `$lynx` reviews correctness and safety. Resolve must-fix findings before polishing.
- `$shepherd` identifies decisions requiring human input.

## Validation

Run the workspace checks before submitting code changes. Report which checks ran and any remaining limitations.

```sh
typos
taplo fmt --check --diff
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --workspace --locked --all-features --exclude imaging_snapshot_tests
cargo doc --workspace --locked --all-features --no-deps --lib
cargo check --locked -p imaging -p imaging_tiny_skia -p imaging_vello_cpu --no-default-features --features libm
```

- For rendering changes, run the affected backends and inspect the outputs. CI runs the full snapshot suite on macOS. Use `IMAGING_CI_GPU_SUPPORT=yes` to require a GPU for GPU tests. See the [snapshot guide](imaging_snapshot_tests/README.md) for focused cases and visual reports.

  ```sh
  cargo test --locked -p imaging_snapshot_tests --all-features
  cargo run --locked -p xtask -- report --backend vello_cpu --generate
  ```

- The `imaging` binary and library share a rustdoc output path. Use `--lib` for library docs and a separate target directory when generating CLI docs.
- For crate-level rustdoc changes, check the generated README with `cargo rdme --workspace-project=imaging --heading-base-level=0 --check`, substituting the affected crate name.
- For feature, dependency or platform changes, check the relevant combinations in [CI](.github/workflows/ci.yml), including the minimum supported Rust version and applicable WebAssembly and bare-metal targets.
