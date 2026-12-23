# Rules for agents in this repo

Everything you need to work here is in this repo. The full pipeline and rules (`PIPELINE.md`, `RULES.md`, `RUBRIC.md`, `roles/`) live in the owner's private pipeline repo; this is the cold-boot touchstone.

1. **Find the stage** in `PIPELINE.md`. The spec is `SPEC.md`, the plan `docs/ROADMAP.md`, the code map `docs/code-map.md`.
2. **Work from an issue.** Take one that is not `in-progress` and not blocked; add `in-progress` before you start. Its body is your brief; an Easy issue has a "Qwen brief" section with the expected results and the code map snippet.
3. **Build and check.** This project is Linux-only (SPEC, R04); say whether you built on the host or in the build container (`$FLAT3D_BUILD_BOX`). Run `tools/check.sh` (it exports a temporary `XDG_RUNTIME_DIR`); the docs check forbids private details.
4. **Open the PR** after the gate passes.
5. **Label the PR** `by:<machine>` and `model:<model>`, and write `Closes #N`, or `Refs #N (code half)` when the WP has a device Q row; the issue closes when that device session passes. Every PR body has `## Verified` listing each done-check command and exit status, and `## Not verified` listing each host skip and its device Q row; never claim a run that was not done.
6. **A failed gate** is reported in the PR; issue edits are handled by the owner or project manager.
7. **Use the project's words** from `SPEC.md` and the rulings in `docs/notes/DECISIONS.md`.
8. **No private details** in code, commits or PR text: no names, e-mail addresses, home paths or machine names. Commit as the no-reply identity.

## Where files live in this repo

- `SPEC.md`, `PIPELINE.md`, `docs/ROADMAP.md`, `docs/code-map.md`, `docs/notes/DECISIONS.md`, `PEERS.md`: requirements, stage, architecture map, binding rulings, and upstream/peer reuse rules ("upstream" means the Upstream section of `PEERS.md`).
- `crates/engine/`, `crates/app/`, `decky/`, `recipes/`, `displays/`, `systems/`: Rust engine (`flat3d-inject`, `flat3d-run`), Desktop Mode app (`flat3d-app`), Game Mode QAM plugin, and game/display profiles.
- `games/<game>/`, `docs/hooks/<id>.md`, `tools/re/test_*.py`: **ruling 52 lockstep triad** — Windows x64 stereo hook source (`tools/build-win.sh`), verified hook map (SHA-256, version, masked `.text` patterns), and pattern-uniqueness unit tests.
- `knowledge-base/wiki/`: reusable Full-SBS failure modes and rendering-pipeline fix playbooks across engines.
- [docs/notes/sbs-hook-loop.md](docs/notes/sbs-hook-loop.md): **the SBS hook discovery & perfection loop** — read before starting any game stereo or hook work.

## Necessary local files kept off this repo

- `CLAUDE.local.md` (gitignored at the repo root): local pointer to the private research folder, build container name, and live worker-delegation recipes. Read it on cold boot before research or disassembly work.
- **Private per-game research folder** (path in `CLAUDE.local.md`): holds each game's working maps (`CODE-MAP.md`, `CODE-MAP-RULED-OUT.md`, `CODE-MAP-HISTORY.md`) and raw worker reports. Never commit or post its files to GitHub; only the verified ruling 52 hook map (`docs/hooks/`) and short issue summaries enter the repo.
  - `CODE-MAP.md`: neutral, factual engine reference (binaries, structs, render targets, pass order, active hooks, and queued leads for open issues).
  - `CODE-MAP-RULED-OUT.md`: preserves all negative proofs in two tiers so no research is lost across issues — **permanent engine hazards** (hardware regressions, destructive drains, global timers, async fence races; off-limits for every issue) vs. **per-issue symptom eliminations** (tagged to `#N`; skipped for `#N`'s symptom, but open to re-audit when a later issue targets a different symptom).
  - `CODE-MAP-HISTORY.md`: reverse-chronological wave syntheses and live hardware measurements.
- **Owned game binaries & local worker credentials/endpoints:** only games you own; no game files, keys, or local paths in the repo.

## Stereoscopic & delegation ground rules

- **Never alternate-eye rendering (AER), ruling 78.** Stereo means two real views rendered in the same frame (`>= 30` real fps, ruling 66). AER is not a route, a fallback or a test step, even when it would be easier.
- **Overseer vs. delegated grunt work.** The primary session plans, searches existing code maps, edits the ruling 52 triad, and verifies on hardware. Bounded code, disassembly, and shader unpacks (one subsystem, call chain, or function family per worker — never "the game") are always delegated to budget worker services configured in `CLAUDE.local.md`, following [docs/notes/sbs-hook-loop.md](docs/notes/sbs-hook-loop.md):
  - **No primary-session disassembly:** never print raw disassembly, shader dumps, or caller/xref sweeps to primary-session stdout (only redirect silently to `/tmp/*.asm` for workers, or check a single `<= 32`-byte instruction window at an already-mapped address to extract ruling 52 pattern bytes).
  - **Search all private map files before slicing, and fold before editing code:** grep `CODE-MAP*.md` and existing worker reports in the game's private folder before launching any worker so mapped ranges are never re-sliced, and fold every wave's **still-possible** and **ruled-out** (permanent hazard vs. `#N`-scoped) proofs into `CODE-MAP*.md` before editing `games/<game>/`.
