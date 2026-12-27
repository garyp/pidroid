---
id: pid-brni
status: open
deps: [pid-tg2e]
links: []
created: 2026-12-27T02:38:15Z
type: epic
priority: 2
tags: [release-2-5]
---
# A calmer conversation and a firmer base for extensions (2.5.0)

The release after 2.4.0. Owner (2026-12-27): work that needs the owner's input upfront moves here. Scope so far, each starting with a brainstorm with the owner: pid-8far (Phase 9, upgrading npm packages on the phone, build); pid-32cv (the design of the signed trusted side, pid-sov5; its build is not scheduled); pid-jlvo (extensions as objects the harness registers, with the owner's open questions); pid-97de (queue messages while a reply runs, and Stop returns them). Tag: release-2-5.

## Acceptance Criteria

Scope agreed with the owner when 2.4.0 ships, then its tickets done or moved out with a note.


## Notes

**2026-12-27T19:40:39Z**

Plan, 2026-12-27 (product manager, with the architect's ordering). What 2.5.0 is for: a calmer conversation (owner decision 37) and a firmer base for extensions, with the two large designs written for the owner. Four lanes that run in parallel:

A. Calmer conversation. One thread in order: pid-wqqs (fold each run of steps, agreed by the owner), pid-k9ex, pid-ymrd, pid-pw8o. After pid-wqqs merges: pid-97de (send while a reply runs, shown as waiting, Stop returns it; short design first), pid-h08p (owner's pick needed), pid-lnpt's card fixes. Any time: pid-hhpk (coloured diffs, stretch). pid-xc34 (search conversation bodies from the list) runs in the runtime under pidroid:conversations, after pid-82bs and pid-xjep.
B. Base for extensions. pid-82bs (runtime starts without a provider) can start at once. pid-jlvo design and pid-a2ta survey are written in parallel; then pid-jlvo is built, then pid-a2ta's moves. pid-32cv (trusted-side design) is a written proposal to the owner and cites pid-a2ta. pid-8far is design and upstream check only; its build is for 2.6.0.
C. Reliability. pid-h213 then pid-jgtp in one thread; pid-6w2b; pid-prjd; one thread for flaky and failing tests (pid-395t, pid-64iq, pid-bj3d, pid-nb8f, pid-o5m9, pid-p2rl, pid-b9oc, pid-e74u, pid-s65u).
D. Small follow-ups, all independent: pid-xjep, pid-koxy, pid-3fzc.

Room is left for the 2.4.0 retrospective's tickets. Not in 2.5.0: phases 11 to 19, agent roles, delete conversation (waits on Pi Durable), the build of the trusted side.
