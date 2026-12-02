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
