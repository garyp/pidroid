---
id: pid-tuoh
status: closed
deps: []
links: []
created: 2026-12-27T19:50:56Z
type: bug
priority: 3
tags: [release-2-5, runtime-js]
---
# A git clone whose response never arrives shows Running with no timeout

Seen in the 2.4.0 update check on a run.cloud emulator, cloning a 9 MiB pack repeatedly through the mock GitHub tunnel: the server got the request, no response arrived, and the script stayed Running for over 5 minutes until Stop. Probably the tunnel lost the response. The app side to look at is that nothing times out.


## Notes

**2026-12-28T20:55:51Z**

Fixed by pid-5sk5: a server that sends nothing for 60 s ends the command with a message (test a_silent_server_ends_the_fetch). Not tried on a device.
