# Rules for agents in this repo

Everything you need to work here is in this repo. The full pipeline and rules (`PIPELINE.md`, `RULES.md`, `RUBRIC.md`, `roles/`) live in the owner's private pipeline repo; this is the short copy.

1. **Find the stage** in `PIPELINE.md`. The spec is `SPEC.md`, the plan `docs/ROADMAP.md`, the code map `docs/code-map.md`.
2. **Work from an issue.** Take one that is not `in-progress` and not blocked; add `in-progress` before you start. Its body is your brief; an Easy issue has a "Qwen brief" section with the expected results and the code map snippet.
3. **Build and check.** This project is Linux-only (SPEC, R04); say whether you built on the host or in the build container. Run `tools/check.sh` (it exports a temporary `XDG_RUNTIME_DIR`); the docs check forbids private details.
4. **Open the PR** after the gate passes.
5. **Label the PR** `by:<machine>` and `model:<model>`, and write `Closes #N`, or `Refs #N (code half)` when the WP has a device Q row; the issue closes when that device session passes. Every PR body has `## Verified` listing each done-check command and exit status, and `## Not verified` listing each host skip and its device Q row; never claim a run that was not done.
6. **A failed gate** is reported in the PR; issue edits are handled by the owner or project manager.
7. **Use the project's words** from `SPEC.md` and the rulings in `docs/notes/DECISIONS.md`.
8. **No private details** in code, commits or PR text: no names, e-mail addresses, home paths or machine names. Commit as the no-reply identity.

## This project

- Project notes and run sheets live in `docs/`; research scripts in `tools/`.
- Only games you own; no game files in the repo.
- **Never alternate-eye rendering (AER), ruling 78.** Stereo means two real views rendered in the same frame. AER is not a route, a fallback or a test step, even when it would be easier.
- **Hunt hooks one section at a time.** Give an agent one bounded section of a game (a subsystem, a call chain, a function family), never "the game". It names and rules out as many candidates as it can inside that section. Record both lists, ruled out (with why) and still possible, on the issue and in the research folder.
- **Working research stays private.** Working code maps, agent reports and disassembly notes for each game go in the owner's private research folder, never in this repo or on GitHub. What does go in the repo: the verified hook map that ruling 52 asks for in `docs/hooks/` (hash, version, each hook with its pattern and how it was found), and short results on issues (addresses, what was ruled out, what is next). Update the game's code map in the research folder after each research session.
- **Where the research folder is:** in `CLAUDE.local.md` at the repo root. It is local to this machine and never committed. Read it before research work.

**Upstream and peers:** see `PEERS.md` at the repo root. When I say "upstream", I mean the repo in its Upstream section; reuse a peer's code only as that file allows.
