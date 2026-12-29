# Project instructions

Read README.md and docs/development.md before making project changes.

The user has requested that this repository stay updated remotely. Commit and
push completed, validated project changes to origin as part of development.
Do not force-push, overwrite unrelated work, or commit secrets. Report any push
failure. Do not claim remote synchronization until the push succeeds.

Archive recoverability is permanent: retain all released format readers and
compatibility fixtures. Do not require existing archives to be converted.

For physical-disk imaging or cloning changes, follow docs/recovery.md.
Exercise read errors, hangs, and disconnects with a simulated source before
trying the recovery logic on hardware.

Do not perform physical-disk writes without explicit authorization for the
specific disposable target. Development authorization alone is insufficient.

## SiYuan project notes

Before planning or changing the project, open [Simulacrum](siyuan://blocks/20261229125651-tl2yjr2)
in the projects notebook. Read the dashboard, Project notes, latest Progress
log entries and Release checklist, even for work outside the feature catalogue.
Follow relevant links to feature entries, desktop and CLI coverage, bench
records and any new topic notes. Use SiYuan block.get_kramdown for bodies,
document.list for discovery and block.get_children for individual entries.
Check current code and evidence against the notes. Flag or reconcile drift.

Maintain the notebook as part of each substantive task, including research,
design, decisions and testing. Record blockers and partial work at handoff.

- Update affected entries in place. Keep permanent F numbers when moving
  features between status pages. Update catalogue totals and dashboard links,
  counts, release blockers and next action when they change.
- Keep rationale, constraints and open questions in Project notes. Record
  actual bench runs in Bench test log and link evidence from Release checklist.
  Keep simulated, virtual and physical results distinct. Omit secrets and
  customer identifiers. Never infer hardware authorization from notes.
- Prepend a dated Progress log entry with the outcome, relevant IDs, commit
  or other evidence, validation limits and next step. Keep the dashboard brief.
- Re-read before edits, preserve unrelated notes and verify changed blocks
  and links after writing. If SiYuan is unavailable, continue safe work and
  report what could not be consulted or saved with a ready-to-apply update.

## UI design

Use the authoritative Canva project linked from [docs/ui_design.md](docs/ui_design.md)
to manage shared components, screens, controls, and user-visible states. Read the
repository catalogue before changing a feature and assess both desktop and CLI
workflows, including work that currently sits behind the CLI.

Implement the Canva design as closely as practical. When testing in the running
app reveals a design that does not work for native Windows controls, supported
window sizes, accessibility, or recovery safety, revise the affected Canva pages
and shared components as part of the same work. Keep the larger 1381 × 864 Canva
canvas. Use the repository catalogue to record implementation status and any
pending design updates.

Do a UI design pass before treating the feature as complete. Review the whole
workflow and adjacent screens for clear hierarchy, readable layouts, consistent
controls, and enough information to make the next decision. Consider setup,
validation, progress, completion, partial results, failures, and interruption
where applicable. Put detailed diagnostics behind disclosure or export. Review
the running app at its default and minimum supported window sizes when the change
affects layout. Record unverified states or follow-up work in the catalogue.
