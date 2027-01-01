# Android manager and session ABI 1

The [Android manager](https://github.com/akshaynexus/OneOS/tree/oneios) is the `app/`
submodule. This reference describes the agreement between its switch scripts and the
OneiOS runtime. Check the actual app revision and runtime version when diagnosing a mismatch.

## Trace a session

1. Verify the runtime package and image metadata for the selected engine. Check the
   [installed state](../CLAUDE.md#existing-phone-installations) before staging changes.
2. Inspect [startup and readiness](startup.md) for the selected backend. The app must
   keep a working return path throughout the switch.
3. Match the [log messages](protocol.md) to that session. Confirm [return to Android](recovery.md)
   separately from the first frame.

For the original Android fork revisions and Gradle results, see the
[November build record](https://github.com/akshaynexus/OneiOS/blob/06aefb0ae31653b13d43756cb82443c01aa40c97/oneos/interface.md).

## Find a reference

| Topic | What it covers |
| --- | --- |
| [Package and staging contract](staging.md) | Runtime layout, image set and phone staging. |
| [Startup and readiness](startup.md) | Switch lifecycle, takeover mode, iKernel, Gunyah and host obligations. |
| [Recovery and connectivity](recovery.md) | Return checks, USB and ADB restoration, hardware backends. |
| [App protocol and log messages](protocol.md) | Overlay mode, session logs, CLI requests, restart and preflight. |

## Section links

Use these links to open individual topics in the full reference.

- <a id="4-how-the-switch-starts-xnuhost"></a>[4. How the switch starts xnuhost](startup.md#4-how-the-switch-starts-xnuhost)
- <a id="6-stop-and-return"></a>[6. Stop and return](recovery.md#6-stop-and-return)
- <a id="6a-usb-and-adb-during-a-session"></a>[6a. USB and adb during a session](recovery.md#6a-usb-and-adb-during-a-session)
- <a id="native-ios-273-update"></a>[Native iOS 27.3 update](protocol.md#native-ios-273-update)
