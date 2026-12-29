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

- Read the native SiYuan databases below as well as the prose. Use database.keys
  and database.render on the first unfiltered view, paging through all rows.
  Document Markdown only contains table references. Use database.items_update
  for changed cells and items_add for new rows. Match by stable feature ID or
  existing record, preserve unrelated fields and verify saved rows and views.
  The IDs below are database IDs, distinct from the blocks displaying them.

| Database | ID | Maintenance |
| --- | --- | --- |
| Features | 20261229134751-6z4x7ad | Permanent F number, category, status, priority, desktop and CLI scope, dependencies, next action and specification link |
| Tasks | 20261229134739-urb4o17 | Work item, status, priority, related F numbers and blocker |
| Release criteria | 20261229134751-zjjnvpn | Requirement, status, evidence link and remaining work |
| Test results | 20261229134752-tk4onog | Actual run, date, build, environment, outcome, evidence and F numbers |
| Decisions | 20261229134752-rd2a9v7 | Decision, date when known, rationale and F numbers |
| Development log | 20261229134753-dx1pyyz | Dated change, commit, F numbers and evidence including limits and follow-up |

Use Features as the current record. Keep specification links stable across
status changes. The original status pages and checklist are reference material.
Use Complete, Preview, Planned, Scope, Explore or Research. Backlog includes
the last four. Keep automated coverage separate from physical readiness.
Use Ready, Planned, In progress, Blocked or Done for tasks. Set priority Next
for immediate work and clear it on completion. Record gates as Open, Later
or Passed with evidence. Update task and gate rows together when applicable.
Use the dashboard views instead of copying counts into prose.

Keep rationale, constraints and open questions in Project notes and link
detailed test records from the tables. Distinguish simulated, virtual and
physical results. Omit secrets and customer identifiers. Never infer hardware
authorization from notes. Add a Development log row at each substantive handoff.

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
