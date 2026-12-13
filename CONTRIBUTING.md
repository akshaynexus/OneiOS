# Contributing to Julfys-iOS

Thanks for helping. Julfys-iOS runs iOS 27 on the Samsung Galaxy S23, and the most useful contributions are fixes for the [known issues](README.en.md#known-issues): GPU lag, Wi-Fi bugs, and the untested areas (display refresh rate, Bluetooth, sensors, camera).

This file is the whole process.

## Before you start

- Check the open [issues](https://github.com/julfy-0/Julfys-iOS/issues) and pull requests so you don't duplicate work.
- For anything bigger than a small fix, open an issue first and describe what you plan to change.
- This project is built on [OneiOS](https://github.com/akshaynexus/OneiOS). Bugs that are not specific to the S23 may belong upstream.

## How to send a PR

1. Fork the repo and branch from `s23-perf-on-main`, the main development branch. Keep the branch focused: one fix or one feature.
2. Commit only the files you changed (`git commit -- <your paths>`). Avoid `git add -A`, so stray files don't slip in.
3. Update the docs in the same commit. If you change behavior, update the README sections it affects (all four languages, or at least the English one; say so in the PR if translations are pending).
4. Test your change and say exactly what you ran. "Not tested on the phone" is fine to write, silence is not.
5. Open the PR against `julfy-0/Julfys-iOS`, branch `s23-perf-on-main`. A draft PR is fine while device testing is pending.

## What to include in the PR

- **What and why:** a short description of the change.
- **Device and software:** the S23 model (e.g. `SM-S911B`), One UI version, how you get root, and the iOS build you tested.
- **Result:** what you saw on the phone, with logs or a short video if the change touches graphics, Wi-Fi, or audio.
- **Status table:** if your change moves a feature in the README status table (for example Wi-Fi from 🟡 to ✅), update the row and mention it.

## Hard rules

- **No Apple files in git.** Never commit IPSWs, kernelcaches, kexts, or generated iOS images. They stay in git-ignored folders, and the tooling fetches them from Apple's CDN.
- **Don't break the way back.** The Volume Up + Volume Down return to One UI must keep working. Changes must not grab the side keys exclusively or write to `/sys/power`.
- **Keep it S23-first.** Support for other phones is welcome, but it must live behind its own profile and must not change S23 behavior.

## Reporting bugs

Open an issue with:

- device model, One UI version, and root method;
- iOS build and Julfys-iOS version;
- what you did, what you expected, and what happened;
- the runtime log (attach it as a file, not pasted inline).

## Adding another device

1. Collect a read-only hardware baseline from the phone first (model, SoC, display, GPU). Don't start by changing anything.
2. Add a separate device profile instead of editing the S23 one. <!-- UPDATE: path to the profiles folder / profile format -->
3. Mark clearly in your PR what is only host-tested and what is confirmed on a real phone.
4. For a broader porting walkthrough, see the upstream [OneiOS porting guide](https://github.com/akshaynexus/OneiOS/blob/main/docs/porting.md).

## License

By contributing, you agree that your changes are licensed under the project's [MIT License](LICENSE).
