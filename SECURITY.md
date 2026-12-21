# Security

swper reads your files, runs commands in a project you open, and installs its own updates, so
security problems matter. Please report them privately, not in a public issue.

## Reporting a problem

Use GitHub's private reporting: the **Security** tab of this repository → **Report a
vulnerability**. Include what you did, what happened, and the swper version (in **About swper**).
A chat export helps if the problem happened in a chat; check it for anything private first.

You'll get a reply within a week. Fixes ship as a signed update, and the report is credited unless
you'd rather it weren't.

## What counts

- A way to make swper run a command, change a file, or read something outside the open project
  without the person approving it, including through text in a file, web page, email or document
  swper reads (prompt injection).
- Anything that makes swper send data off the computer other than what the README lists (the
  model download, update checks, and Gmail once the person connects it).
- Getting another program on the computer to talk to swper's model server or its page bridge.
- Installing an update that isn't signed with swper's update key.

## Out of scope

- The model giving a wrong or unhelpful answer, unless it leads to one of the above.
- Commands the person approved, or ran with **Run commands without asking** turned on.
- Problems in llama.cpp or the Qwen models themselves: report those upstream as well.

## Supported versions

Only the latest release gets fixes. swper updates itself, so that's the version almost everyone runs.
