---
type: Feature map
title: Koma source coverage
description: Trace handoff leads to Windows behavior, candidate code and verification gaps by provider.
status: draft
generated: {by: wittgenstein, at: "2026-12-28T11:16:05Z"}
verified: []
sources:
  - {id: tests, resource: 'repo:///docs/verification/tests.csv', title: Test results by crate and suite}
  - {id: leads, resource: 'repo:///docs/coverage/Folio-Coverage.csv', title: Folio source index and dispositions}
  - {id: targets, resource: 'repo:///docs/coverage/Behaviors.csv', title: Windows checklist}
  - {id: providers, resource: 'repo:///docs/coverage/Providers.csv', title: Provider evidence}
  - {id: cases, resource: 'repo:///docs/FEATURE-MATRIX.md', title: Integration scenarios}
  - {id: restoration, resource: 'repo:///docs/coverage/Restoration.csv', title: Restoration requirements}
---

# Koma source coverage

`Behaviors.csv` groups 564 targets: 511 review targets, 35 Windows equivalents, 16 candidates, one restricted routing choice and one historical delivery step.[^targets]

`Folio-Coverage.csv` retains F0001–F2745: 1,900 mapped, 143 Windows equivalents, 30 replacements, 137 duplicates, 511 internal, 8 platform-only and 16 candidates. Join feature IDs to `Behaviors.csv` and `Providers.csv`. Duplicates reference their canonical ID. M and K refer to brief lines; A01 and V02 to owner decisions.[^leads][^targets][^providers][^cases]

| File | SHA-256 |
|---|---|
| Folio-Handoff/Folio-Coverage.csv | `5afe396301926790c5235e782e71fc639969a01e329a434e0171f56f08b7b204` |
| M · Folio-Handoff/YCoding-Mac.md | `140b5a2d3bc46a8df5570eea5cb24a62ae768a4670c1f7800fa9d927a28613df` |
| K · Koma-Complete-Product.md | `d1c7e2a64499daa08cfb47182320fac95ff99c47fd356aee96bfa67352c20f51` |

The handoff pins JHenTai `a4280350fd6c9726d5c311ae90e3988c38970cb4` (`v8.0.18+348`) and nhentai OpenAPI `2.0.0+31a48cf` (44 operations). An indexed endpoint is not permission to use it.

## Read the provider columns

| Label | Meaning[^providers] |
|---|---|
| Native / Local | App implementation / local equivalent |
| EH lead / API lead | Upstream reference, not verified access |
| Review / Unknown | Requested check / insufficient evidence |
| Separate / Isolate | Separate account / keep sources apart |
| Restricted / Replace | Preserve TLS and permissions / Windows alternative |
| External / Folder | Authorized service / its synchronized folder |
| Combine / Offline error | Merge successes / keep local data when offline |
| Candidate / Not requested | No approved workflow inferred |

## Verification

All 547 in-scope targets have source paths. Of 564 targets, 458 have related checks, 90 have scenarios only and 16 need scope review. H26 records past delivery, not permission to publish.[^targets][^cases]

[Test results](../verification/tests.csv) from Koma 0.2.0 record 236 passes on macOS ARM64 and 241 distinct MSVC x64 passes under Wine, excluding two repeated child-process results.[^tests]

All simulated, Windows and live results in `Providers.csv` are `Not run` until the checks run on 0.4.0.[^providers]

Match the feature ID in `Behaviors.csv` to its named checks, then find the crate and test name in `tests.csv`. One check can support several targets without closing a matrix case.[^targets][^tests][^cases]

H09 opens `koma-gallery:` links. H15 sends images through Windows Share. Koma is not a Share target.[^cases]

Snapshot codes identify files without granting folder access. Verify remote delivery and deletion separately.[^targets]

## Restoration

`Restoration.csv` maps each restoration requirement of the 0.4.0-alpha.5 work to its code, its checks and the last result. It is separate from the 564 original targets, which stay unchanged.[^restoration]

[^leads]: Folio-Coverage.csv, ID and Reference.
[^targets]: Behaviors.csv, Feature ID and implementation.
[^providers]: Providers.csv, one row per ID.
[^cases]: docs/FEATURE-MATRIX.md, scenario IDs.
[^tests]: docs/verification/tests.csv, Test and platform results.
[^restoration]: Restoration.csv, one row per requirement.
