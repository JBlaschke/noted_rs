+++
id = "01M9SY6DNVZS8JAG15ZS5YMNRZ"
kind = "todo"
title = "Onboard new user: A. Lovelace"
parent = "01M6DPMPN23TA05G041K85P5Y0"
position = "F"
tags = ["hpc", "onboarding"]
created = "2026-12-14T09:30:00Z"
updated = "2026-12-14T10:02:11Z"

[todo]
workflow = "new-user-account"
state = "open"
due = "2026-12-20"

[[todo.stages]]
id = "k3f9qz"
name = "Request Okta PAM OPA"
status = "done"
updated = "2026-12-14T09:45:00Z"

[[todo.stages]]
id = "p7m2xa"
name = "Provision Slurm account"
status = "in_progress"
note = "waiting for the project code"
updated = "2026-12-14T10:02:11Z"

[[todo.stages]]
id = "w4h8bn"
name = "Set storage quota"
status = "not_started"

[[todo.stages]]
id = "c9t5re"
name = "Send welcome mail"
status = "not_started"

[[resources]]
id = "r8c1dn"
url = "https://slurm.schedmd.com/sacctmgr.html"
title = "sacctmgr manual"
archive = "sha256:4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78"
archived_at = "2026-12-14T09:50:00Z"

[[resources]]
id = "j2v6ys"
url = "https://example.org/hpc/onboarding-checklist"
note = "internal checklist, not archived"
+++

Account request from the [onboarding notes](noted:01M6DPMPN23TA05G041K85P5Y0).

Create the account with `sacctmgr`; see <https://slurm.schedmd.com/sacctmgr.html>.
