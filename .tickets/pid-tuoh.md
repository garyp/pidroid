---
id: pid-tuoh
status: in_progress
deps: []
links: []
created: 2026-12-27T19:50:56Z
type: bug
priority: 3
tags: [release-2-5, runtime-js]
---
# A git clone whose response never arrives shows Running with no timeout

Seen in the 2.4.0 update check on a run.cloud emulator, cloning a 9 MiB pack repeatedly through the mock GitHub tunnel: the server got the request, no response arrived, and the script stayed Running for over 5 minutes until Stop. Probably the tunnel lost the response. The app side to look at is that nothing times out.

