# Upstream A2UI conformance data (vendored test data)

NOTICE: The files in this directory, except this README, are copied unchanged from the A2UI project,
https://github.com/a2ui-project/a2ui, at commit `7a776e7a476b61215ec68c6511f3b8f1921d6e24`
("chore(release): bump npm package versions for release (#4373)", 2026-11-23), Copyright 2024 Google LLC,
licensed under the Apache License, Version 2.0 (`LICENSE`). They are test data, not a dependency.

That commit is the release of `@a2ui/agent` 0.2.1 and `@a2ui/web_core` 0.16.1. The repository has no tag for the JS
or Dart releases; `a2ui_core` 0.9.0 and `a2ui_flutter` 0.5.0 were published the same day, and these files are
byte-identical at that commit and on `main` at `36725ee` (2026-11-26). The examples are also identical to
`a2ui_flutter-0.5.0/a2ui_explorer/assets/examples/v1_0/`, where they were copied from.

| Here | Upstream |
|---|---|
| `examples/*.json` (43) | `catalogs/basic/v1/examples/` |
| `e2e/*.yaml` | `conformance/e2e/` (`login_form_action`, `newsletter_signup`, `restaurant_list_booking`, `missing_surface_error`) |
| `markdown_subset.yaml` | `conformance/adapter/markdown_subset.yaml` |
| `data_model.yaml`, `data_model_pointers.yaml`, `data_deletion.yaml` | `conformance/core/` |

## Pairing

The JS and Dart A2UI packages are upgraded together: both sides validate, and upstream `main` has unreleased breaking
validation changes on both. `runtime-js/test/a2ui.test.mjs` (`a2ui_pairing_pinned`) checks that the lockfiles hold
exactly these versions; on an upgrade, change all four, re-vendor these files from the matching commit and update
the NOTICE above.

<!-- pairing: read by a2ui_pairing_pinned -->
- `@a2ui/agent` 0.2.1
- `@a2ui/web_core` 0.16.1
- `a2ui_core` 0.9.0
- `a2ui_flutter` 0.5.0
