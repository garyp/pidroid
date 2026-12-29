---
id: pid-tvw6
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, core, release-2-7]
---
# Measure and size the runtime memory and CPU budgets from the phone

Agent heap 256 MiB, 2 s CPU slice, code mode 2 VMs of 64 MiB and 10 s, image decode 480 MiB, 50 MP and 16,384 px a side are fixed on every device. Measure on a low and a high memory phone, then size them from the device. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Each budget names its resource and measurement.

