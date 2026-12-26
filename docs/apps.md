# Installing apps on the phone

How an unencrypted `.ipa` becomes an app in the iOS guest, without a PC. The installer is `oneios-ipa`
(`userland/store`); the OneiOS app's **Apps** tab and the Android side's inbox are two front ends to it.

```
Apps tab (OneiOS app) --HTTP 127.0.0.1:8098--> oneios-ipa watch --> sign, trust, install, register
Android / PC --files--> /private/var/oneios/ipa-inbox --------^
```

## The service

`userland/store/appwatch.conf` starts `oneios-ipa watch --port 8098 --bind 127.0.0.1 --inbox /private/var/oneios/ipa-inbox`
at boot. It listens on loopback only.

| Request | What it does |
|---|---|
| `GET /apps` | Lists the apps LaunchServices knows, as JSON |
| `POST /install?mode=user` | Body: the IPA. Installs a **User** app: its own bundle container, deletable from the Home Screen |
| `POST /install?mode=system` | Body: the IPA. Installs a **System** app (the default); also copied to `/Applications` when registration needs it |
| `POST /uninstall?id=BUNDLE_ID` | Removes the record, every container of that ID and a System install's copy in `/Applications` |
| `POST /uicache` | Registers the apps under `/var/jb/Applications` again |

An install signs every Mach-O ad hoc, loads the CDHashes into the user trust cache (`kern.oneios_trust_load`,
`runtime/ikernel/src/trustcache.rs`), moves the bundle into its container and registers it. Encrypted binaries are refused.
No restart of iOS is needed.

The kernel accepts a trust load only from the installer's own path (`LOADERS` in `trustcache.rs`), so the binary must be
at `/var/oneios/sapd/bin/oneios-ipa` or `/var/oneios/native-sapd/oneios-ipa`.

## The inbox

The watcher installs each `NAME.ipa` once, then moves it to `done/` or `failed/` with a `NAME.ipa.json` result beside it.
Copy to `NAME.ipa.part` first and rename, so a half-copied file is never picked up. The default is a System install; for a
User app name the file `NAME.user.ipa`, or put the line `mode=user` in `NAME.opts` beside it. From a PC, with iOS stopped or
running:

```sh
oneios-tool phone ipa-queue App.ipa     # leave an IPA for the installer
oneios-tool phone ipa-queue --list      # the inbox and the results
```

`ipa-queue` first adds files the IPA's own `CodeResources` leaves out (`ipa_seal.rs`): some repackaged IPAs miss a few,
and iOS then refuses the bundle.

## The Apps tab

`userland/OneiOSApp/LinuxUIKit/OneiOSAppsTab.m`, part of the `oneios-app` guest part. It installs from a file or a URL,
as User or System, searches, shows details and uninstalls. Each app carries a `USER` or `SYSTEM` badge. The list holds
what this installer put there (the `_OneiOSStore` marker in the bundle container). The front end is adapted from TrollStore
(MIT; `LICENSE.TrollStore` stays beside it); it has no root helper and no CoreTrust bypass.

## Building and placing it

`userland/store/build.sh` builds and signs `oneios-ipa` for the guest and needs the iPhoneOS SDK. When `oneios-ipa` is in
the kit folder, the add-on carries it with its service and enables it:

```sh
oneios-tool phone refresh-addons --sapd-kit KIT --ipa oneios-ipa    # a phone that already has the kit
oneios-tool phone install-addons --kit KIT --ipa oneios-ipa         # the first time
```

`install-addons --disable-sapd` places the installer without enabling the storefront service.

The inbox has a host test: `cc -Wall -Wextra -Werror -I userland/store userland/store/oneios_inbox.c
userland/store/tests/test_inbox.c -o /tmp/test_inbox && /tmp/test_inbox`.
