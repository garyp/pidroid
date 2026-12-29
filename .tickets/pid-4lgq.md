---
id: pid-4lgq
status: open
deps: []
links: []
created: 2026-12-29T13:53:42Z
type: epic
priority: 2
tags: [limits, owner-observations]
---
# Limits come from the environment

Epic (tag: limits). Owner decision 40 (2026-12-29): limits should mainly stem from environmental constraints such as storage and RAM, and features should scale to them. The audit of today's limits is docs/superpowers/references/2026-12-29-limits-audit.md (pid-933s). The product manager ranks the children.


## Notes

**2026-12-29T14:06:05Z**

Owner, 2026-12-29: "Keep the split as you're proposing but move npm packages into 2.6.0". The split (product manager's proposal, with that change): 2.6.0 holds the review diff fixes (pid-vx0r, pid-vzsn, pid-3s58); the wrong or silent results (pid-96gc, pid-7l5s, pid-9yue, then pid-c4ex); seeing what a version contains (pid-9r3c) with shared review step 1 (pid-qabj); git and files scaling to storage as one lane (pid-ruzu, pid-neg4, pid-pqqz with pid-nz33, pid-859d); archiving (pid-5ncb); one waiting mechanism with answers as entries (pid-fixt, pid-jrvy); and all of the npm packages work (pid-u2z3, pid-1l8y, pid-vdfw, pid-o3g1, pid-7zx0, then pid-g9js and pid-m75h last, with pid-c5au which pid-m75h needs). Product manager's additions to 2.6.0: node:path (pid-u9h8), which the loader's design decides, and the time zone in Date and Intl (pid-g4yv), because date libraries from npm would otherwise silently use UTC; removing pidroid:time may follow in 2.7.0. 2.7.0 holds settings pages, skills as an extension and reviewed change step 2 (pid-h045, pid-a55s, pid-oe8z, pid-1m5w), built-ins as installed extensions (pid-0q79, pid-2rqs), pidroid:bytes and the DeviceError export (pid-qe48, pid-g0fy), the pull request button (pid-ye08), and the remaining limits (pid-i2gg, pid-rflm, pid-ddfq, pid-01r0, then the P3 ones). The trusted side's preparation (pid-ln4k, pid-alfp) stays tagged 2.6.0 until the architect says where its Rust split falls. Tag for the later release: release-2-7.
