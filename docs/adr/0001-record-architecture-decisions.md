# 0001. Record architecture decisions

- **Status:** Accepted
- **Date:** 2026-11-27

## Context

Trama's product and architecture decisions need to be traceable: what was decided,
why, and which alternatives were rejected. Without a record, decisions get re-discussed
or silently changed during implementation (see [principle P2](../principles.md#p2--decisions-belong-to-the-maintainer)).

## Decision

Significant decisions are recorded as **Architecture Decision Records (ADRs)** in
`docs/adr/`.

- One file per decision: `NNNN-short-title.md`, numbered in order.
- Each ADR has: **Status**, **Date**, **Context**, **Decision**, **Consequences**,
  and optionally **Alternatives considered**.
- Status values: `Proposed`, `Accepted`, `Superseded by NNNN`, `Deprecated`.
- An accepted ADR is not rewritten. A changed decision gets a new ADR that supersedes it.
  An accepted ADR may still get **dated entries** that record what happened after it was
  accepted, without changing what it decided: a measurement, a calibration or the status of
  what was built (see the dated sections of
  [ADR 0009](0009-curator-pipeline.md) and the status at the end of
  [ADR 0007](0007-tech-stack.md)). An ADR whose decision is changed in part says so in its
  status and links the ADR that amends it, as ADR 0009 does for
  [ADR 0010](0010-curator-asks-only-about-people-and-projects.md).
- ADRs go through the normal workflow: issue → pull request → squash merge.

## Consequences

- Every significant decision has a short, permanent explanation next to the code.
- Changing a decision requires writing down why, which makes changes deliberate.
- Small overhead per decision; only decisions that affect architecture, scope or
  technology choices need an ADR.
