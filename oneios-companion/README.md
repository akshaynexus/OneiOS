# OneiOS Companion

An Android app in One UI style that installs OneiOS on a rooted phone and switches to iOS. It needs no PC.

- **Set up iOS**: gets the newest OneiOS runtime from GitHub, then `oneios-tool` on the phone downloads Apple's files and builds the image. It goes on with the screen off, and a stopped setup continues later. Needs about 39 GB free while it runs.
- **Start**: shows whether the phone is ready and switches to iOS. A full-screen page follows each step while iOS starts and keeps the phone from being used by accident.
- **Apps**: adds decrypted IPA files, as a user app or a system app. They are handed to iOS at the next switch.
- **Options**: engine, jailbreak environment, runtime settings, and backups of the shader caches.
- **Help**: ways back to One UI, common questions and logs.

## Layout

- `core/`: plain Kotlin. Every root script and every decision, tested without a phone.
- `app/`: the Android screens.
- `tools/shell-test.sh`: runs the generated scripts against a fake stage. Never run it on a phone.

## Test

    ./gradlew :core:selfTest :core:flowTest :core:setupTest

Each prints `ALL PASSED`. `tools/setup-root-test.sh <core classpath> <root script>` runs the setup against the real root script with a stand-in runtime, in a throwaway root on a PC. `tools/shell-test.sh <scripts-dir>` then runs the scripts that `SelfTestKt <scripts-dir>` writes out.
It sets file owners, so run it as root or with `unshare -r`.

## Build

Needs JDK 21, the Android SDK, and a GitHub token (classic, `read:packages`) for the One UI libraries:

    export GH_PACKAGES_USER=<GitHub name> GH_PACKAGES_TOKEN=<token>
    ./gradlew :app:assembleDebug

The APK is written to `app/build/outputs/apk/debug/`.

## On the phone

- Allow the app in the root manager.
- Start offers setup when OneiOS, its runtime or its iOS image is missing. The Galaxy A35, A55 and A56 need an iOS 16.5 image, which this app can't make yet.
- Installing apps needs an iOS-side installer that reads `/private/var/oneios/ipa-inbox`. The Apps tab checks for it and says so when it is missing.
- To come back to One UI, hold Volume Up and Volume Down for 3 seconds. If the phone is stuck, hold Power and Volume Down.

## Root script

`app/src/main/assets/root/oneios_root.sh` is an unchanged copy from the OneOS app (branch `oneios`, commit `9aabb282`), under the Apache License 2.0. Update it from there, not here.
