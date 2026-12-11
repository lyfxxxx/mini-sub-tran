# mini-sub-tran Agent Index

> Progressive-disclosure index (`<= 40` lines). Read only the document needed for your task.

| Task Scenario | Authoritative Document / Script |
| :--- | :--- |
| UI colors, typography, layout, components & `G3-UI` gates | `docs/ui-design-system.md`, `docs/ui-layout-spec.md` |
| UX workflows, keyboard/quality gates & remediation plan | `docs/ux-design-system.md`, `docs/ux-remediation-plan.md` |
| Motion tokens, physical spring curves & `G3-MOTION` gates | `docs/motion-design-system.md` |
| Progressive dev workflow (`L1/L2/L3`), branch/worktree policy & `G3-WF` gates | `docs/development-workflow.md` |
| Product & UI redesign specifications | `docs/superpowers/specs/` |
| Implementation plans | `docs/superpowers/plans/` |
| Static UI & workflow gate commands (Windows: `pnpm.cmd`) | `pnpm.cmd check:ui`, `pnpm.cmd check:workflow` |
| Full cross-platform verification harness | `scripts/verify.ps1`, `scripts/verify.sh` |

## Non-Negotiable Guardrails

- Develop on a named feature branch (never edit code directly on `main`); use an isolated Git worktree only when explicitly requested in the prompt.
- Match workflow depth (`L1` direct on branch / `L2` plan + independent verification / `L3` full Superpowers) to task scope and complexity per `docs/development-workflow.md`.
- Never modify `crates/core`, `src-tauri`, or `src/bindings.ts` during frontend-only UI work.
- Keep this file `<= 40` lines; do not inline CSS tokens, checklists, or code blocks here.
