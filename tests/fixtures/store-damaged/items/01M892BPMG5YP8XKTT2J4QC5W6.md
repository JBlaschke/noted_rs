+++
id = "01M892BPMG5YP8XKTT2J4QC5W6"
kind = "todo"
title = "Stale state: stored done, is open"
parent = "01M7W37D0YW87APZXF4CKGN2K7"
position = "k"
created = "2026-11-25T10:00:00Z"
updated = "2026-11-25T10:15:00Z"

[todo]
state = "done"

[[todo.stages]]
id = "i4t8uf"
name = "Write"
status = "done"
updated = "2026-11-25T10:15:00Z"

[[todo.stages]]
id = "w9e3nc"
name = "Review"
status = "not_started"
+++

Defect: one stage is not started, so the state is `open`, but the file says `done`.
