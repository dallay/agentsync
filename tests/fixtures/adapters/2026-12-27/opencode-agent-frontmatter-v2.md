---
name: reviewer
description: Reviews current changes for correctness.
mode: subagent
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: shell
    resource: "*"
    effect: deny
steps: 8
---
Review current changes and report findings with file paths.