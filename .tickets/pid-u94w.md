---
id: pid-u94w
status: open
deps: []
links: []
created: 2026-12-27T22:18:07Z
type: task
priority: 3
parent: pid-brni
tags: [runtime-js]
---
# Keep images from using up the conversation search budget

pidroid:conversations search counts inline image data against SEARCH_BUDGET_CHARS, so a few large photos can leave older text unsearched and the Chats list says only part was searched (review of pid-xc34).

