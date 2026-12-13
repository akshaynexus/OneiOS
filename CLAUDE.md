# CLAUDE.md

@AGENTS.md

The shared rules for this repository are in [AGENTS.md](AGENTS.md). Read them first. The notes below are specific to Claude Code.

## Claude Code notes

- **Branch:** work on `s23-perf-on-main`.
- **Stay in the repo.** Don't edit files outside this repository, and don't run commands on the connected phone (ADB, root shell) unless the user asks for that exact action.
- **Before changing code**, read the relevant `docs/` page and the files you are about to edit. Don't guess at the architecture.
- **Never commit Apple files** (IPSWs, kernelcaches, kexts, generated images), even if they appear in the working tree.
- **Be honest about testing.** After a change, say what you ran and what you could not run (anything that needs the phone).
- **Match the user's language** in replies. Keep replies short and lead with the code or the result.
- **Docs:** keep the four README translations in sync when you change behavior, or say which ones are pending.