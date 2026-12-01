---
title: Proactivity evidence
description: What this Rust build does and doesn't measure about background work.
sidebar:
  order: 9
---

This Rust build has no proactivity engine, so it has no proactivity evidence to report.

There is no observer, no source queue, no preparation allowance and no nudge model. A schedule is a timed prompt with a saved model and chat, and its run history shows whether it ran, was skipped or failed. That history is a record of the schedule, not a measurement of how often Nod noticed an open need.

## What you can check

- In **Scheduled**, select a schedule's name to see its runs and their status.
- **Usage** lists each scheduled model request, its model, tokens, cost when known, and failure reason.
- A skipped run says `Missed while Nod was not running.` A failed run keeps the provider's specific reason.

## What this doesn't show

It doesn't show:

- whether a nudge would have been useful or unwanted;
- a false-alarm or missed-need rate;
- time saved, response rate, or an effect on your work;
- a comparison with another assistant.

Any number for those would need a field study with real owners and a defined comparison. Nod doesn't have one for this build.

## Related resources

- [Proactivity engine](/how-it-works/proactivity/)
- [Schedules](/use/schedules/)
- [Scheduled work](/use/tasks/)
- [Spending and usage](/use/spending/)
