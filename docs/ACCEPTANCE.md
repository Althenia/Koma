---
type: Analysis
title: Koma 0.4.0-alpha.1 acceptance
description: Release checks for the pre-release and their results.
status: draft
verified: []
sources:
  - {id: matrix, resource: 'repo:///docs/FEATURE-MATRIX.md', title: Desktop and provider scenarios}
  - {id: inventory, resource: 'repo:///docs/coverage/README.md', title: Implementation scope}
---

# Koma 0.4.0-alpha.1 acceptance

Not ready for release. No check has been recorded for this version. The [coverage index](coverage/README.md) maps 547 behaviors to code, and all 79 [acceptance scenarios](FEATURE-MATRIX.md) are open.[^inventory][^matrix]

## Verification

| Check | Result |
|---|---|
| Formatting, Clippy, tests and release build on macOS and Windows | Not run |
| Every control in the [feature map](design/feature-map.csv) on macOS | Not run |
| Install, upgrade from 0.3.0, uninstall | Not run |
| Speed and memory with 5,000 local books | Not run |
| Live ExHentai and nhentai accounts | Not run |

[^matrix]: docs/FEATURE-MATRIX.md, scenario IDs.
[^inventory]: docs/coverage/README.md.
