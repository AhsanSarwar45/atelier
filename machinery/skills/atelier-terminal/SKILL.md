---
name: atelier-terminal
description: Terminal sessions, output and processes.
---

# Terminal sessions

Use `atelier terminal list` before opening a new shell. Confirm the working
directory. Send input to the returned session ID with `atelier terminal send ID --text TEXT`.
Read output with `atelier terminal read ID --wait SECONDS`. Verify completion
before repeating a command.

Check process ownership with `atelier process show PID` before stopping work.
Close only sessions you own.
