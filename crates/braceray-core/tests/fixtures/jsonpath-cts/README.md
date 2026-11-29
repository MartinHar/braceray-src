# JSONPath Compliance Test Suite (vendored)

`cts.json` is the RFC 9535 compliance test suite from
<https://github.com/jsonpath-standard/jsonpath-compliance-test-suite>, commit
`20ebdcce5008c8a777ee9c80ad853ecf606950b5` (fetched 2026-11-29), unchanged.

- License: **BSD-2-Clause** (see `LICENSE`, and `NOTICE`: Copyright 2020 VMware, Inc.),
  which is on Braceray's allow-list. It is test data only and is not shipped in any binary.
- Used by `crates/braceray-core/tests/jsonpath_cts.rs`.

To update: download `cts.json`, `LICENSE` and `NOTICE` from a newer commit and change
the commit above.
