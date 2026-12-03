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
