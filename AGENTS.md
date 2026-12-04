# mini-sub-tran Agent Index

> Progressive-disclosure index (`<= 40` lines). Read only the document needed for your task.

| Task Scenario | Authoritative Document / Script |
| :--- | :--- |
| UI colors, typography, layout, components & `G3-UI` gates | `docs/ui-design-system.md` |
| UX workflows, keyboard/quality gates & remediation plan | `docs/ux-design-system.md`, `docs/ux-remediation-plan.md` |
| Local dev workflow, worktree/branch rules & `G3-WF` gates | `docs/development-workflow.md` |
| Product & UI redesign specifications | `docs/superpowers/specs/` |
| Implementation plans | `docs/superpowers/plans/` |
| Static UI & workflow gate commands (Windows: `pnpm.cmd`) | `pnpm.cmd check:ui`, `pnpm.cmd check:workflow` |
| Full cross-platform verification harness | `scripts/verify.ps1`, `scripts/verify.sh` |

## Non-Negotiable Guardrails

- Develop in an isolated Git worktree on a feature branch (never edit code directly on `main`).
- Never modify `crates/core`, `src-tauri`, or `src/bindings.ts` during frontend-only UI work.
- Keep this file `<= 40` lines; do not inline CSS tokens, checklists, or code blocks here.
