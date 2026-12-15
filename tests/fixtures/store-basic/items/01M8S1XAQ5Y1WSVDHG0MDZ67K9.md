+++
id = "01M8S1XAQ5Y1WSVDHG0MDZ67K9"
kind = "todo"
title = "Maintenance window in January"
parent = "01M6DN6WYECRE402J5P3RY7C9J"
position = "k"
tags = ["hpc", "maintenance"]
created = "2026-12-01T15:00:00Z"
updated = "2026-12-12T07:35:00Z"

[todo]
state = "open"
due = "2027-01-12"
estimate_hours = 6

[[todo.stages]]
id = "a9r3lo"
name = "Announce the window"
status = "done"
updated = "2026-12-02T09:00:00Z"

[[todo.stages]]
id = "f6u2ei"
name = "Drain the nodes"
status = "in_progress"
updated = "2026-12-12T07:30:00Z"
owner = "sam"

[[todo.stages]]
id = "d1z7gs"
name = "Update the firmware"
status = "blocked"
note = "the vendor has not released the image"
updated = "2026-12-12T07:35:00Z"
+++

Planned for the second week of January.

- [ ] book the machine room
- [x] tell the users

The spare part is tracked in [the PSU order](noted:01M8XTP8BSYMGJHS4EQ884F7XP).
