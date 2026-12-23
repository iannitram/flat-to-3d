# SBS Hook Discovery & Perfection Loop

This playbook defines the loop for finding, debugging, and verifying stereoscopic Full-SBS (`3840x1080`) game hooks under rulings 52, 66, and 78. Read [AGENTS.md](../../AGENTS.md) and `CLAUDE.local.md` first.

```mermaid
flowchart TD
    A["1. Cold boot: pick unblocked issue or defect (mark in-progress)"] --> B["2. Search private CODE-MAP*.md and knowledge-base/wiki/"]
    B --> C{"Concrete untested candidate already mapped?"}
    C -->|"Yes"| D["5. Implement 1-view-neutral ruling 52 triad, build, and gate"]
    C -->|"No or gap in map"| E["3. Derive math signature and fan out bounded unpacks to workers"]
    E --> F["4. Fold still-possible and ruled-out proofs into CODE-MAP*.md"]
    F --> C
    D --> G["6. Run live Full-SBS hardware check (>= 30 real fps, zero AER)"]
    G --> H{"Visual parity, FPS, HUD, and check.sh pass?"}
    H -->|"Pass"| I["Update CODE-MAP*.md, post issue summary, and open PR"]
    H -->|"Fail or regression"| J["Record failure proof in CODE-MAP-RULED-OUT.md and HISTORY"]
    J --> B
```

## Role Split: Overseer vs. Delegated Workers

- **Overseer (primary session):** Picks the issue, searches the entire private game research folder and `knowledge-base/wiki/`, turns visual/log defects into exact mathematical constraints, slices bounded disassembly ranges to `/tmp/*.asm`, synthesizes worker reports into `CODE-MAP*.md`, implements the 3-file ruling 52 changes, and judges live hardware captures.
- **Delegated workers (configured in `CLAUDE.local.md`):** Always handle disassembly, shader dumps, caller/xref tracing, and bounded function-family unpacks in parallel (cloud APIs such as OpenRouter or Anthropic, CLI coding agents, or local `llama.cpp` / OpenCode models).
- **Mechanical primary-session disassembly ban:** Never print raw disassembly, SPIR-V dumps, or binary-wide xref sweeps to primary-session stdout — not even "quick" 30-line peeks after a regression or context compaction. The primary session may only (a) redirect `objdump` / `spirv-dis` silently to `/tmp/*.asm` as worker input, or (b) inspect a single `<= 32`-byte window at an **already-mapped** address solely to extract exact ruling 52 pattern bytes. Never hand a worker "the game" unbounded.

## The Six Steps

### 1. Cold Boot: Pick Issue & Load Touchstones
1. Pick an unblocked issue (or active sub-defect) and mark it `in-progress` per [AGENTS.md](../../AGENTS.md).
2. Read `CLAUDE.local.md` for the local private research directory and active worker-delegation recipes.
3. Open the game's 3-file modular map in the private research folder (creating the split if a new game only has one file):
   - `CODE-MAP.md`: neutral, factual engine architecture, structs, render-target lifecycles, pass order, active hooks, and open leads (written by what the code does, not biased to one bug).
   - `CODE-MAP-RULED-OUT.md`: two-tier negative-proof registry preserving all research across issues — **(a) permanent engine hazards** (hardware-bisected regressions, destructive queue drains, global timers/counters, `0 -> 1` async fence wrappers, ruling 78 AER; never patch for any issue) and **(b) per-issue symptom eliminations** (tagged to `#N` with disassembly proof; do not re-test for `#N`'s symptom, but explicitly open to re-audit when a new issue investigates a different symptom).
   - `CODE-MAP-HISTORY.md`: chronological wave syntheses and live hardware probe measurements (newest at top).
4. Search [knowledge-base/wiki/](../../knowledge-base/wiki/README.md) for matching engine, graphics API, or symptom tags.

### 2. Search Existing Code Map & Reports First (Mandatory Gate)
- Before slicing or delegating **any** address range — including on a cold boot, after context compaction, or when a live check surfaces a new regression symptom — `grep` across **every** markdown file in the game's private research folder (`CODE-MAP.md`, `CODE-MAP-RULED-OUT.md`, full `CODE-MAP-HISTORY.md`, and existing raw worker `*.md` reports) plus [knowledge-base/wiki/](../../knowledge-base/wiki/README.md) for the candidate RVAs/VAs, struct offsets, and subsystem names.
- If neutral engine/struct facts exist only in `CODE-MAP-HISTORY.md` or an older worker report, promote them into `CODE-MAP.md` immediately so `CODE-MAP.md` stays the complete architectural index. Never re-slice an address range already covered by an existing report unless a specific unanswered question inside that range is documented.
- Check `CODE-MAP-RULED-OUT.md` Tier A permanent engine hazards before proposing any candidate. Never treat an `#N`-scoped Tier B symptom elimination from an earlier bug (for example, *"does not write 2D refraction color"*) as off-limits when debugging a different symptom (such as shadow darkness, foliage culling, or reflection stretch).
- If a concrete, bounded candidate is already mapped and ready to verify, go straight to **Step 5** instead of spawning workers.

### 3. Derive Mathematical Signature & Fan Out Bounded Unpacks
1. Express the symptom mathematically before hunting bytes: render-scale atlas coordinates (`u`, `v`, `rect.x0..x1`), pixel seam position, `view_index` vs. `g_main_view_index` branch, `(0, 0)` dispatch truncation (`sub reg, rect.x0`), shared temporal history ping-pong, or async `0 -> 1` single-submit fence contract.
2. Slice **3–6 bounded `.text` ranges** (`~500–1,800` lines of `objdump -d -M intel` each — one function family, call chain, or descriptor table per worker) and fan them out in parallel using a recipe from `CLAUDE.local.md`.
3. Require every worker report to return:
   - Exact VAs, register/stack arithmetic, and struct offsets tagged `Observed`, `Derived`, or `Inferred`.
   - **Positive / Still-Possible Candidates** with exact instruction bytes and a 1-view-neutral ruling 52 fix sketch.
   - **Ruled-Out Items** with instruction-level disassembly proof.

### 4. Fold Every Wave into `CODE-MAP*.md` Immediately (Gate Before Step 5)
- **Hard gate:** never edit `games/<game>/` (**Step 5**) while unfolded worker reports from **Step 3** exist. Fold the wave first so context compaction or mid-test debugging never loses findings or triggers duplicate slices.
- Save raw worker markdown reports in the game's private research folder and index each report at the bottom of `CODE-MAP.md` with its exact unpacked `.text` RVA/VA range(s).
- Fold neutral architectural facts (struct offsets, `TI_*` render targets, pass ordering, UV formulas) and open leads into `CODE-MAP.md`.
- Record negative proofs in `CODE-MAP-RULED-OUT.md` under the right tier — **permanent engine hazard** if patching breaks engine invariants, or **per-issue `#N` symptom elimination** if it merely does not explain `#N` — and prepend a short wave summary to `CODE-MAP-HISTORY.md` so no research is lost or repeated.

### 5. Implement in Ruling 52 Lockstep & Run the Gate
1. Craft a unique masked `.text` byte pattern (`count == 1` across `.text`) that is **1-view neutral** (flat play and single-view passes behave identically).
2. Keep zero raw image-base literals (`0x14...`) or hardcoded RVAs (`module_base + 0x...`) anywhere in `games/<game>/{include,src}`, including C++ comments.
3. Update all three repo files in 1:1 lockstep:
   - `games/<game>/` (`include/` + `src/`)
   - `docs/hooks/<id>.md` (table row + prose site/patch counts)
   - `tools/re/test_<game>.py` (site count, hook/patch kind assertions)
4. Cross-build inside `$FLAT3D_BUILD_BOX` (`tools/build-win.sh`), run the game's `tools/re/test_<game>.py` against the local executable, and run `tools/check.sh` (`exit 0`).

### 6. Verify Live on Full-SBS Display Hardware
1. Launch with the glasses in Full-SBS 3D mode (`3840x1080 @ 60 Hz`) and two real views per frame (never AER, ruling 78).
2. Verify in the runtime log that every ruling 52 site reports a unique match and sustained frame rate holds **`>= 30.0` real fps** (ruling 66).
3. Capture a Full-SBS frame plus `4x` zoomed left/right crops of the target visual feature; inspect the images directly to confirm stereo parity, true depth disparity, zero new artifacts, and `~0 px` HUD disparity.
4. Stop the game process cleanly by exact executable name (`pkill -x <Game>.exe`, **never** `pkill -f`) and clean temporary capture files in `/tmp`.
5. **If the check fails or regresses:** revert the unverified site, record the exact failure and proof in `CODE-MAP-RULED-OUT.md` and `CODE-MAP-HISTORY.md`, and loop back to **Step 2** (search the full private research folder for the newly implicated subsystem before slicing any new worker wave).
6. **If the check passes:** update `CODE-MAP*.md` (and add a reusable [knowledge-base/wiki/](../../knowledge-base/wiki/README.md) entry when a cross-game pattern was solved), post concise verification evidence on the issue, and open the PR following [AGENTS.md](../../AGENTS.md) Rules 3–8.
