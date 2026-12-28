---
id: pid-7wc6
status: open
deps: []
links: []
created: 2026-12-28T10:33:31Z
type: feature
priority: 3
tags: [runtime-js]
---
# Consider offering blame in the git tool

isomorphic-git 1.46.0 adds blame (one record per line: commit, author, original line; refuses binary files). The git tool (runtime-js/src/builtins/git) does not offer it. Source: the diff of 1.45.16 to 1.46.0, seen in pid-7n1o.

