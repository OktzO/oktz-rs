# PN/LID Identity Merge Design

**Date:** 2026-12-27
**Status:** Approved (approach A)

## Problem

Bot stores WhatsApp identities under `users.user_key`. Same person can have two rows: PN key (`628...`) and LID key (`lid:...`). Legacy JSON migration imported both keys, and some runtime mutations still write LID keys. Leaderboard renders both rows because name resolution maps LID to PN only for display, not for storage. Turso currently has 22 active PN/LID duplicate pairs; Balqis has PN `6281252763396` (2,474,770) and LID `lid:185048682758267` (100,000).

## Goal

One canonical user row per person: PN key when PN is known, `lid:<id>` only while PN is unknown. Mapping is stored as alias in `lid_cache` and `users.lid`, never as composite key.

## Approach (A: canonical PN + alias + aggressive merge)

- `lid_cache` stays the PN alias source. Resolver maps `lid:<digits>` to PN before store reads, mutation targets, quoted/mentioned targets, leaderboard rank lookup, and user caches.
- When mapping LID -> PN is discovered (`UpsertLidCache`) or at boot, merge existing LID row into PN row in the same SQLite transaction.
- Merge sums additive values (`koin`, `saldo`, `bank`, `exp`, inventory qty, stats, chat messages), takes `max` for energy/caps/counters, unions access/features/cooldowns/quests/plots/memberships, prefers PN profile fields, sets PN `lid`, and tombstones every deleted LID row in `sync_outbox` + `sync_tombstones` so Turso deletes the shadow row.
- Boot cleanup scans all active `lid_cache` mappings and merges every existing duplicate; idempotent and safe to rerun on every boot and after Turso pull.
- Leaderboard relies on merged storage (no duplicate row). No display-only aggregation.
- Aggressive memory policy: canonical resolver reads `lid_cache` SQLite directly (no alias RAM cache); any merge/cleanup immediately invalidates all `StoreContext` caches and runs `PRAGMA shrink_memory` so stale user rows cannot stay in RAM.
- Existing non-relational JSON mode remains unchanged; relational/Turso is the target.

## Merge policy

- `koin`/`saldo`/`bank`/`exp`: sum, clamp to existing max limits; `-1` unlimited stays `-1`; level recomputed from merged exp.
- `energi`: max (or `-1` if either unlimited).
- Profile/string fields: PN value if non-empty/non-`Unknown`, else LID.
- Flags: logical OR. Timestamps `last_seen`: latest. Counts: max.
- Child tables: per-table merge as above; deleted LID keys get outbox `delete` tombstones.
- After merge, LID user row physically deleted locally; remote gets `deleted=1` via outbox.
